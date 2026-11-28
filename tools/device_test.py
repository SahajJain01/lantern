#!/usr/bin/env python3
"""Lantern acceptance suite on a real phone + KDE Plasma (Wayland) desktop.

    python3 tools/build.py install && python3 tools/device_test.py   # items 1-7, 9-13, 15-20, 22-23, 34-38, 40-41, 44-53, 55-60
    python3 tools/device_test.py --manual                            # also 8, 14, 21, 24-27, 33, 42-43, 54 (a person)
    python3 tools/device_test.py --only 12 13                        # by number or name
    python3 tools/device_test.py --nested                            # windows in a nested KWin
    python3 tools/device_test.py --state                             # print phone state
    python3 tools/device_test.py --manual --only 26                  # Plan 4b: Connect from a notice
    python3 tools/device_test.py --pair                              # Plan 4c: two phones (28-30)
    python3 tools/device_test.py --pair --manual                     # also 31 (cable pull), 32 (PIN)
    python3 tools/device_test.py --only 39                           # explicit: undo + set up again
    python3 tools/device_test.py --restore-permissions               # end of acceptance: undo grants
    python3 tools/build.py testaudio && python3 tools/device_test.py --only 55 56 57 58 59 60
                                                                     # window audio (test app)

Items (60; 43 automatic, 8, 14, 21, 24-27, 33, 42, 43 and 54 only with --manual; 28-32 only with
--pair, 31 and 32 also with --manual; 39 only when named in --only):
     1 session_starts_on_plug              11 title_is_label
     2 open_settings_creates_one_display   12 ime_unicode_text
     3 second_open_focuses                 13 clipboard_both_ways
     4 resize_reflows                      14 usb_yank_restores_keyboard (manual)
     5 close_quits                         15 phones_keep_their_entries
     6 app_exit_closes_window              16 not_on_this_phone_notice
     7 daemon_kill_restores_phone          17 clipboard_setting_off
     8 usb_yank (manual)                   18 keyboard_setting_off
     9 companion_linked                    19 disconnect_and_connect
    10 catalogue_tracks_phone              20 tray_menu (real session bus, unlocked desktop)
                                           21 unlock_prompt (manual, PIN phone, Sahaj types)
                                           22 swipe_phone_never_prompts (Xiaomi, no PIN)
                                           23 per_phone_folders (restarts lanternd)
                                           24 autoconnect_on_remembers_off (manual, 2 replugs)
                                           25 autoconnect_off_asks_on_plug (manual, replug, tray)
                                           26 connect_from_entry_opens_app (manual, Sahaj clicks)
                                           27 unlock_prompt_at_connect (manual, PIN phone, Sahaj types)
                                           28 two_phones_live (--pair)
                                           29 clipboard_fans_out (--pair, both unlocked)
                                           30 one_phone_failure_isolated (--pair)
                                           31 unplug_one_keeps_other (--pair --manual, cable pull)
                                           32 lock_one_keeps_other (--pair --manual, O = Motorola, PIN)
                                           33 replug_keeps_requested_app (manual, replug, Sahaj clicks)
                                           34 notices_close_on_quit (restarts lanternd, real session bus)
                                           35 adb_found_without_path (restarts lanternd, PATH=/usr/bin:/bin)
                                           36 poisoned_ime_original_heals (Lantern keyboard pre-enabled)
                                           37 keyboard_change_is_logged (another keyboard mid-session)
                                           38 notification_access_granted (setting off and on)
                                           39 remove_takes_access_back (explicit, --only 39)
                                           40 phone_notification_shows (real session bus)
                                           41 notification_click_opens_its_app (real bus, test seam)
                                           42 notification_real_click (manual, Sahaj clicks)
                                           43 saved_pin_unlocks (manual, Motorola, Sahaj types once)
                                           44 agent_reads_settings_tree (lantern mcp)
                                           45 agent_taps_and_goes_back (lantern mcp)
                                           46 agent_types_into_test_screen (lantern mcp)
                                           47 his_input_pauses_the_agent (lantern mcp)
                                           48 agent_open_takes_no_focus (real desktop, unlocked)
                                           49 ui_automation_in_use_by_another_tool (lantern mcp)
                                           50 agent_types_while_his_window_is_focused (real desktop, unlocked)
                                           51 agent_clipboard (lantern mcp)
                                           52 agent_notifications (real bus and desktop, unlocked)
                                           53 agent_unlock_when_unlocked (lantern mcp)
                                           54 agent_unlock_pin_phone (manual, Motorola, Sahaj types once)
                                           55 window_sound_reaches_the_pc (test app, test sink)
                                           56 window_microphone_only_while_recording (test source)
                                           57 window_audio_settings_off (settings.toml)
                                           58 agent_window_gets_no_audio (lantern mcp)
                                           59 helper_kill_leaves_no_audio_rule (kills the helper)
                                           60 audio_rule_limit_is_reported (cap file, two test apps)
A full automatic run prints `43/43 PASS` when everything passes.

Plan 8a items 44-50 (automatic, SERIAL) act as an AI agent: each runs `lantern mcp` on pipes
(`McpClient`, argument vector `lantern mcp`, JSON-RPC 2.0 by line), opens its windows only through
`open_app` and closes them in its cleanup (the final cleanup stops any `lantern open` an agent
item caused that still runs). Tree texts and pictures stay in memory: nothing an agent reads is
printed or logged. Each of 44-50 reads `accessibility_enabled`, `accelerometer_rotation` and
`user_rotation` before it starts and, once Lantern's UiAutomation is released, fails if any of
them differs from its before value at its end (Android writes the rotation keys back itself at
each detach; the suite and the helper write none of them). 44, 45 and 47-50 refuse to start
while Settings already has a Lantern window on the phone (its cleanup would close a window he
opened). 44 reads Settings' tree (at least 50 elements, some with text, not truncated); within
1 s after the read `accessibility_enabled` reads 1, 3 s after it the value it had before (the
suite never writes it), then `uiautomator dump` works (its file deleted unread); the helper
logged `ui: attached` and `ui: detached` and no element text. 45 taps the Battery entry (else
Storage; neither: it fails touching nothing; both offscreen in a short window or not laid out
at all: it scrolls them into view first), waits for another page, presses back, takes a
screenshot (PNG header only) and checks display 0's focused app is unchanged (read before the
scrolls). 46 types into the
companion's test screen (enabled once the companion is ready on the current link, disabled in
cleanup) and reads it back from the test screen's log line; the text must come through UI
automation (the helper's `ui: type … done`, no keyboard commit; design amendment 21). 47 has "his" Settings window scroll
(LANTERN_DEBUG_INPUT steps); once his first step is seen (plus 0.5 s for its frame to reach
lanternd) an agent's tap on the test screen is refused `user_active` and its read_tree works; 4
s after his last step the tap goes through (refuses a locked desktop without --nested). 48 (real
desktop, unlocked; refuses --nested and a locked desktop) checks KWin's active window is
unchanged by an agent's `open_app`. 49 refuses to start while any `uiautomator` runs on the
phone, waits until Lantern's UiAutomation is released, starts another holder (`adb shell 'echo
$$; exec uiautomator events'`, its output never read: the pid its own shell printed, kept across
`exec`, must be listed by `pidof uiautomator`), checks read_tree is refused `ui_in_use` while the
holder keeps running, kills that pid only and reads again within 5 s; cleanup kills only the
holders it started, by their printed pid. 44 and 49 print `SKIP <n> <name> (cannot judge: …)`
when `accessibility_enabled` already reads 1 (one of his accessibility services is on): their
check can't see Lantern's attach and release then. That is not a pass (the summary then reads
fewer than N/N PASS): Sahaj decides (switch the service off for a re-run, or accept it as
unjudged). 50 (real desktop, unlocked) opens "his" Settings window as he does (`lantern open
--phone`), makes it KWin's active window (by script; with --manual by his own click on its title
bar after KWin's focus is reset to no window, so his window holds KWin's last input as in real
use: a scripted activation is no input) and checks that after an agent opens the test screen
the phone's focused display is his window's again within 5 s and stays there 2 s (fix 5 (a)),
that the agent's typed text reaches its own window's test screen while his window is focused,
through UI automation (design amendment 21: the focused display his window's again within 3 s
after the type, lanternd's restore; the helper's `ui: type … done`, no keyboard commit; on a failure
it prints the timeline and the helper's type lines, numbers only).
Backstops: each agent item records in the suite's state file, before acting, what it owes (item
44's dump file; the Settings/companion windows it opens: the ids its `open_app` answered or that
came since its before-list, with lanternd's MainPID). The
final cleanup (also of a later run, after a killed one) deletes an owed dump file and closes only
those exact recorded window ids that are still that package on that phone while the same
lanternd runs; a record without ids (an answer lost) is warned about, never closed by guess. The
state file is validated and written atomically; one that can't be read is never treated as
empty or overwritten: the items that write it fail first (the agent items' records, and the
notification items' permission originals), touching nothing.

Plan 8b items 51-54 use the five tools Plan 8b adds to `lantern mcp`. 51 (refuses a phone that
reads locked or unreadable) keeps the phone's clipboard as read_clipboard answers it in memory
only (never printed; a clip marked sensitive or without plain text ends the item unjudged before
any write), writes and reads back `lantern-agent-<tag>`, checks Klipper keeps his text, pastes it
into the test screen (press_key 279) and checks the helper logged the write once and no phone
copy to the PC; then the same with `clipboard_sync = false`. Its cleanup restores Klipper's text
first, then settings.toml, then writes the phone's earlier text back. 52 (real desktop; refuses
--nested and a locked desktop) lists a synthetic notification, opens it with open_notification
(a new window owed like open_app's spawn; fires on a Lantern display, KWin's active window
unchanged), then opens a second one in the same window. 53 calls unlock_phone on an unlocked
phone (already_unlocked; the helper's `lock: agent query: unlocked`, no stretch). 54 (manual,
the Motorola only; refused before any change on --nested, without --manual, for another phone,
on a locked desktop, with Do Not Disturb, with the phone locked or unreadable, with "Remember
<phone>'s PIN" on or clipboard sync off) locks the phone, gets `waiting` (no saved PIN) and one
"Unlock your <phone>" notice, has Sahaj dismiss it (unlock_phone must not bring it back; the
tray's Unlock row stays) and type the PIN once through the tray row; the suite never types a
PIN. 51, 53 and 54 check that a stretch an agent's lock read opens logs `lock: phone locked
(agent)` before `lock: agent query: locked` (locked{agent} before lock_state).

Window audio items 55-60 (automatic; need `python3 tools/build.py testaudio` first) each run
inside an AudioRig. It refuses (`SKIP <n> <name> (REFUSED: <why>)`, never a pass) before any
change when SERIAL is not attached, reads locked or unreadable, its audio mode is not
MODE_NORMAL (a call), a test APK is missing, `pactl` does not answer, or settings.toml has
app_sound or pc_microphone off. Otherwise it installs the throwaway test app
dev.lantern.test.audio (item 60 also dev.lantern.test.audio.b) and grants it RECORD_AUDIO (the
companion never gets it), writes the helper's cap file /data/local/tmp/lantern-test-audio-cap
for item 60 (`1`, before lanternd restarts), makes /run/user/<uid>/lantern-test-audio/ (0700)
with two FIFOs, loads a `module-pipe-sink` lantern-test-sink and a `module-pipe-source`
lantern-test-source on them (ending at once, defaults put back, if either PC default changed),
and restarts lanternd with LANTERN_DEBUG_AUDIO_SINK/SOURCE naming them: every window's sound
goes to the test sink and its microphone comes from the test source (a 440 Hz tone the suite
feeds; with the source seam no echo canceller starts), never his real output or microphone.
Before the first tone or capture each item reads both seams in lanternd's own environment
(/proc/<MainPID>/environ; else REFUSED) and shows the route: the app first plays at amplitude
0 until the window's `pw-cat --playback` runs with `--target lantern-test-sink` and `pw-link -l`
links its outputs only to the test sink's ports (a capture likewise only from the test source);
a link anywhere else ends the item at once (FAIL "linked to a non-test device"), a route not
shown within 5 s refuses it. The test nodes are unloaded only once lanternd runs without the
seams (or not at all); otherwise they stay loaded and the line says how to remove them.
The suite reads the test sink in memory only (a tone's share, never written anywhere). Its
exit, each step guarded and held against SIGTERM/SIGHUP: stop the test apps, settings.toml as
it was, the cap file removed, lanternd's environment put back (restart), the reader and feeder
stopped, a default naming a test node put back, exactly its two module ids unloaded, the test
apps uninstalled, the FIFO directory removed. The final cleanup (audio items in the run) and
the preflight (audio items selected) unload any module naming the test sink or source,
uninstall both test apps and remove the cap file (before their lanternd restart, so no new helper
session reads a leftover cap) and the test nodes and the FIFO directory (after it). Item 57
records settings.toml's bytes, and each exact content it is about to write, in the suite's state
file before each edit; every run's preflight puts back a recorded leftover only while the file
still holds what item 57 wrote (changed since: not written, one WARNING). 55: the app's 1000 Hz
tone reaches the test sink (share >= 0.9), one `pw-cat --playback` naming the window's node, two
more audio mixes on the phone, routed to the remote submix, the phone's audio settings table
unchanged, nothing left after the close. 56: a `pw-cat --record` (and status `recording`, echo
`off`) only while the app records, fed only by the test source (`pw-link -l`, no monitor port),
the app hears the feed. 57: `pc_microphone = false` ends a running capture; with app_sound and
pc_microphone off a new window gets no rule; put back, it gets both. 58 (agent): an agent's
window gets neither rule and no capture while its app records. 59: the helper killed mid-sound
(the one pid its quoted pgrep lists, else REFUSED) leaves no rule, no child and the settings
table as it was. 60: with the cap at 1 the second test app's window opens with both halves
`unavailable` ("the phone's limit of audio rules is reached").

Plan 7 item 43 (manual, the Motorola only, real session bus; refused before any change with
--nested, without --manual, on a locked desktop, with Do Not Disturb on, for another phone, with
the phone locked or its lock state unreadable, with its "Remember <phone>'s PIN" row already on,
with clipboard sync off, with no default wallet, with KDE Wallet locked or unreadable, or with
an item already saved): the suite clicks the row on, Sahaj types the PIN once into Lantern's
dialog (it says "Lantern will remember it"), then lanternd unlocks the phone with the saved PIN
by itself after a lock and after a lanternd restart, each result awaited, with no unlock notice;
the cleanup switches the row off and checks no item is left; if it could not, the final
cleanup's backstop switches the row off (and, when it was the one to switch it off, waits up to
75 s for lanternd's confirmed delete) before it counts wallet items and before its restart, and
reports anything left in words, never as a command. Once the suite has locked the phone, Sahaj
doesn't unlock it himself. The suite reads the wallet only through `ReadAlias("default")`, that
collection's `Locked` property and `SearchItems` (item paths), counts items only after reading
that collection unlocked, and passes `--auto-start=no` on every Secret Service call: never a
secret, never a monitor of the Secret Service, never a start of it.

Plan 6 items: 38 checks the companion's notification access is granted (listed in
`enabled_notification_listeners`, `notif_access` in the record, status `notifications` ready),
then sets `notifications = false` (settings.toml saved and restored), disconnects and connects
SERIAL and checks the access was taken back with every other app's listener left as it was. 39 is
EXPLICIT (never in a default run; name it in --only): with SERIAL attached and served `ready`
(else it refuses before touching anything) it stops lanternd, runs `lantern undo-setup --serial
SERIAL` (which takes the access back, uninstalls the companion and removes SERIAL's menu
entries), starts lanternd and connects SERIAL, which sets the phone up again.

Items 40-42 (phone notifications; real session bus and desktop, they refuse --nested) post
synthetic notifications (`Lantern test <marker>`, item 42 `Lantern test 42 <marker>`, marker
`lantern-test-<pid>-<n>`) through the companion's shell-only TEST_NOTIFY, with its test screen
enabled (once the companion is ready on the current link) and POST_NOTIFICATIONS granted for
the item. The permission's original is recorded in the suite's state file
($XDG_STATE_HOME/lantern-device-test/state.json); no item revokes it (a revoke kills the
companion's process): `--restore-permissions` does, at the end of the acceptance run, only on
attached phones lanternd will not start a session on by itself (disconnected in the tray, i.e.
`lantern status` lists them `off`, or lanternd not running, which it judges from two facts that
must both hold: lanternd's socket under /run/user/<uid> does not answer, and no lanternd process
of this user exists), checked again right before each revoke; a corrupt state file or a
failing `adb devices` touches nothing. Cleanup restores his settings first, then cancels each
test notification, then disables the test screen, each step guarded; the suite's last cleanup
cancels any test notification still posted (enabling the test screen again for it) and closes
a window lanternd opened for a click. 40 checks the KDE
notification (texts, hints, the Open action), replace, close, the focus rule and
`notifications = false`; 41 restarts lanternd with LANTERN_TEST_NOTIF_ANY_SENDER=1 and clicks
with `busctl emit ActionInvoked`; 42 has Sahaj click one popup and one from the history
(refused on a locked desktop or with Do Not Disturb on). The
test seams (the click seam, and the unplug grace of 0 that items 24-26 and 33 set) never outlive
a run: a value found set is never treated as an original, the preflight removes a leftover one
(and says so), and SIGTERM/SIGHUP unwind like Ctrl-C so every environment change is put back.
A SIGTERM/SIGHUP that arrives while any cleanup block runs (an item's own cleanup, an
environment or two-phone exit, the final cleanup) is held until the outermost running block has
finished, then the run aborts (inside the final cleanup it is dropped). From the first one on,
both signals are ignored and failing writes to stdout/stderr (a closed terminal, a dead `tee`)
are swallowed, so every restore step runs exactly once. The final cleanup also removes any test
seam still set and leaves lanternd running whenever it ran before the run.

Privacy: every session-bus monitor of the suite reads `busctl monitor --json=short` and stores
only Lantern's own notices (Notify app_name `Lantern`) or the run's synthetic notifications (by
their marker), plus text-free messages (the id reply, CloseNotification, the signals, each with
its exact signature); any other Notify is stored as its type and serial only, and every other
message or non-JSON line is dropped before anything is written. Other apps' notification texts
are never kept or written.

Manual items never read stdin. Before any item runs, the suite prints every selected manual
item's steps for Sahaj (he answers through chat, often minutes later, so he gets the whole
list up front and does it at his pace); each manual item prints its own steps again (`>>>`) when
it starts. Every wait for him (a replug, a click, a PIN) waits on something the suite can see
(adb's device list, `lantern status`, the lanternd journal, logcat, `dumpsys trust`) for up to
LANTERN_MANUAL_WAIT seconds (default 3600). A phone asleep on its own screen timeout counts as
released (`wakefulness` from `dumpsys power`), so a slow answer never fails a release check. A
replug is always his: `adb reconnect` once left the Xiaomi in a non-adb USB mode (18d1:4e11)
until a physical replug, so the suite never uses it.

--pair (Plan 4c) runs only the two-phone items (the PAIR set: 28-32), each inside
`two_phones`: exactly SERIAL and OTHER attached, where OTHER is
LANTERN_OTHER_SERIAL, else the only other attached `device`. It saves the PC clipboard,
settings.toml (then `autoconnect = false`) and both device records' `off`/`live`, reads both
phones' baselines, lifts LANTERN_SERIAL and connects both phones; if a phone is PIN-locked it
asks Sahaj to unlock it (only with --manual). Its cleanup puts all of that back, checks both
phones released and restored with lanternd stopped, and leaves lanternd serving SERIAL.
Item 28 opens Settings on both phones at once (two windows, displays, forwards and app_ids);
29 copies on the PC and on each phone's test screen (enabled on both only during the item; the
PC clipboard is put back); 30 kills SERIAL's helper and disconnects SERIAL while OTHER keeps a
Settings window; 31 has Sahaj pull SERIAL's cable for at least 15 s while OTHER keeps one.
Single-phone items 33 and 34 (not --pair): 33 has Sahaj pull the cable, plug it back in and click
Connect on "<phone> is plugged in", which still opens the Settings app offered while the phone
was out (LANTERN_SERIAL lifted, so only SERIAL may be attached); 34 checks a lanternd restart
closes a "Connect your <phone>" it showed.

Plan 4b (phone switchboard) items: 2 checks the window's app_id from the phone's names (the
primary phone keeps `lantern.<pkg>`, any other gets `-p<tag>`), 10/15/16 the per-phone entries
(`Exec=... open --phone <serial>`), 11 the per-phone `windows.json` size key, 19 `lantern
disconnect|connect <serial>` and the record's `off`, 20 the tray's phone checkmark row (and, since
Plan 7, that its "Remember <phone>'s PIN" checkmark row 100n+3 is there; noted, not clicked), 22 the
per-phone Unlock row, 23 the per-phone menu folders (each phone a top-level category), 24 the `live`/`off` flags with autoconnect on,
25 the "<phone> is plugged in" notice with autoconnect off, 26 "Connect your <phone>" opening the
app after Connect. Other phones may stay plugged in for every item but 24, 25 and 26: the
preflight pins LANTERN_SERIAL, but those three lift it and fail at once ("unplug other phones")
while any other phone is attached, so run them as their own `--only 24 25 26` pass with only
SERIAL's phone attached. The first
`build.py install` of Plan 4b migrates the real KDE menu once (journal: `menu migrated:
primary=...`); check it by hand as docs/HANDOFF.md says, it is not an item.

lanternd serves only LANTERN_SERIAL's phone during the run: the suite sets
`LANTERN_SERIAL=<SERIAL>` in the systemd user environment (restarting lanternd) if it isn't set
there, and puts the previous value back (restarting again) at the end. Item 24 lifts it for its
own steps, and so do items 25 and 26 and `two_phones` (--pair).

Needs: lanternd installed as the systemd user unit (tools/build.py install), the phone
(LANTERN_SERIAL, default 20e9318) authorized over USB, KWin's scripting D-Bus (qdbus6) and
Klipper's D-Bus (items 13, 17, 21, 22). Opens only com.android.settings, org.lineageos.jelly and the
companion's test screen (enabled only during items 10, 12, 13, 17, 21, 22, 29, 37, 40-42, 43, 46
and 47), and the throwaway audio test app (installed only during items 55-60), each
for a few seconds, and touches no other window. Items 13, 17, 21, 22 and 43 save the PC clipboard's text and put it back
afterwards; items 17 and 18 also save ~/.config/lantern/settings.toml and restore it (or remove it
if it was absent); item 18 restarts lanternd with the keyboard off and back on; item 19
disconnects the phone in Lantern for ~15 s and connects it again; item 20 does the same through
the tray menu over the session bus (and saves a screenshot of the screen to the log dir); item 24
sets `autoconnect = true` in settings.toml (restored afterwards), has Sahaj replug the phone
twice and restarts lanternd; item 25 sets `autoconnect = false` (restored), has Sahaj replug
the phone once and connects it through its tray row; item 26 disconnects the
phone, refuses an open of Settings and has Sahaj click Connect on the "Connect your <phone>"
notification (real desktop only), then closes the Settings window it opened. Items 21, 22,
25-27, 32-34 and 43 log the session bus's Notify calls to the log dir and print only matched
summaries; items 40-42 log only their own synthetic notifications (see Privacy above).
Prints one PASS/FAIL line per item; exits 1 if any item failed.

The window items (2-6, 11-13, 17, 22) need frames from the compositor, which a locked Plasma session
does not give. --nested (or LANTERN_TEST_NESTED=1) runs every test window in a private headless
`kwin_wayland --virtual` (no Xwayland, no DISPLAY) on its own D-Bus instead, with scratch XDG
config/data/state/cache and runtime dirs (removed afterwards, with anything that ran in them);
the windows keep the real XDG_RUNTIME_DIR and reach it by absolute WAYLAND_DISPLAY. That bus
starts from a config file without service directories (BUS_CONFIG, not `--session`), so it can
activate nothing; `--nested-check` (no phone, no lanternd) starts the nested KWin, runs one
script on it and checks nothing else runs with its scratch path, then stops it.
That compositor gives no keyboard focus, so the text items prepend the window's `focus` debug
step there. The clipboard still goes through the real session (lanternd's clipboard client and
Klipper).
"""
import argparse
import base64
import codecs
import fcntl
import itertools
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import xml.etree.ElementTree as ET
from datetime import datetime

SERIAL = os.environ.get("LANTERN_SERIAL") or "20e9318"
# The second phone for --pair: LANTERN_OTHER_SERIAL, else (resolved in main) the only other
# attached phone (`pick_other`).
OTHER = os.environ.get("LANTERN_OTHER_SERIAL") or None
LANTERN = shutil.which("lantern") or str(Path.home() / ".local/bin/lantern")
UNIT = "lanternd.service"
SETTINGS = "com.android.settings"
JELLY = "org.lineageos.jelly"
COMPANION = "dev.lantern.companion"
LANTERN_IME = "dev.lantern.companion/.LanternIme"
# Per phone, the values a session must restore: {serial: {stay_on, ime, imes}} (global
# stay_on_while_plugged_in, secure default_input_method and enabled_input_methods), read with no
# session on that phone (`read_baseline`). LANTERN_STAY_ON_RESTORED overrides SERIAL's stay_on.
BASELINES = {}
STAY_ON_SESSION = "7"  # Session.STAY_ON in the helper
JOURNAL = "/data/local/tmp/lantern-session.json"  # JournalStore.PATH in the helper
RESIZE_LOGICAL = 900
KILL_SIGNAL = "TERM"  # item 7; --signal=KILL
MANUAL_RUN = False  # --manual: items that need a person run; replug() refuses without it
# s: how long a step waits for Sahaj (he answers through chat, often minutes later)
MANUAL_WAIT = int(os.environ.get("LANTERN_MANUAL_WAIT", "3600"))
LOG_DIR = Path(tempfile.mkdtemp(prefix="lantern-device-test-"))
NESTED = None  # the Nested compositor while --nested
IME_TEXT = "Tiếng Việt 👍việ"  # item 12: the EditText after text + compose + finish
ANSI = re.compile(r"\x1b\[[0-9;]*m")


class Fail(Exception):
    pass


class CannotJudge(Fail):
    """The item can't judge its claim on this phone as it is (e.g. an accessibility service of
    his is on): reported as SKIP with the reason, never as a PASS."""


class Refused(CannotJudge):
    """The item refused to start (the phone absent, locked or in a call, `pactl` silent, the test
    app not built, …), before it changed anything: reported as `SKIP <n> <name> (REFUSED:
    <why>)`, never as a PASS."""


class Abort(Fail):
    """A Fail that ends a `wait_until` at once: an observed mistake the wait can never recover
    from (he dismissed the notification instead of clicking it). A plain Fail inside a polled
    predicate is a transient read (lanternd restarting, adb busy) and is polled again."""


def check(cond, msg):
    if not cond:
        raise Fail(msg)


def abort_if(cond, msg):
    """Inside a polled predicate: ends the wait (and the item) at once when `cond` holds."""
    if cond:
        raise Abort(msg)


def note(msg):
    print(f"    {msg}", flush=True)


def sh(*args, timeout=20, check_rc=True, env=None):
    r = subprocess.run([str(a) for a in args], capture_output=True, text=True, timeout=timeout,
                       encoding="utf-8", errors="replace", env=env)
    if check_rc and r.returncode != 0:
        raise Fail(f"{' '.join(map(str, args))} -> {r.returncode}: {r.stderr.strip()}")
    return r.stdout


def adb(*args, timeout=20, serial=None):
    """`adb -s <serial or SERIAL> ...` with a timeout."""
    return sh("adb", "-s", serial or SERIAL, *args, timeout=timeout).replace("\r", "")


def wait_until(what, timeout, fn, interval=0.1):
    """Polls fn until it returns a truthy value; returns (value, seconds). A Fail raised by fn
    is retried until the timeout (it names the last one); an Abort ends the wait at once."""
    t0 = time.monotonic()
    last = None
    while True:
        try:
            last = fn()
        except Abort:
            raise
        except Fail as e:
            last = None
            err = e
        else:
            err = None
        if last:
            return last, time.monotonic() - t0
        if time.monotonic() - t0 > timeout:
            raise Fail(f"{what}: not within {timeout} s" + (f" ({err})" if err else ""))
        time.sleep(interval)


# --- lantern / systemd ---------------------------------------------------------------------

def status():
    try:
        r = subprocess.run([LANTERN, "status"], capture_output=True, text=True, timeout=10)
    except OSError as e:
        raise Fail(f"lantern status: {e}")
    except subprocess.TimeoutExpired:
        raise Fail("lantern status: no answer within 10 s")
    if r.returncode != 0:
        raise Fail(f"lantern status -> {r.returncode}: {r.stderr.strip()}")
    try:
        return json.loads(r.stdout)
    except ValueError as e:
        raise Fail(f"lantern status: not JSON ({e})")


def phone_status(serial=None):
    """`serial`'s entry in `lantern status`'s `phones` (default SERIAL), or {}."""
    serial = serial or SERIAL
    for phone in status().get("phones", []):
        if phone.get("serial") == serial:
            return phone
    return {}


def record_path(serial=None):
    """`companion::record_path`: `[A-Za-z0-9._:-]` kept, any other character `_`, and a leading
    `.` (or an empty name) gets a `_` first."""
    name = re.sub(r"[^A-Za-z0-9._:-]", "_", serial or SERIAL)
    if not name or name.startswith("."):
        name = "_" + name
    return devices_dir() / f"{name}.json"


def device_record(serial=None):
    """`serial`'s device record (default SERIAL) as a dict, {} if absent or unreadable."""
    path = record_path(serial)
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError):
        return {}


def lantern_cmd(cmd, serial=None):
    """`lantern connect|disconnect [serial]`: the status report lanternd answered with (as
    JSON)."""
    args = [LANTERN, cmd] + ([serial] if serial else [])
    r = subprocess.run(args, capture_output=True, text=True, timeout=10)
    if r.returncode != 0:
        raise Fail(f"lantern {cmd} -> {r.returncode}: {r.stderr.strip()}")
    return r.stdout.strip()


def systemctl(*args, check_rc=True):
    return sh("systemctl", "--user", *args, timeout=60, check_rc=check_rc)


def wait_daemon(timeout=10):
    """Waits until lanternd answers `lantern status` (its socket is up), whatever it serves.
    Call it before any status poll that must not fail right after a `systemctl restart`: until
    the new lanternd binds its socket, `lantern status` says "lanternd is not running"."""
    st, _ = wait_until("lanternd answering", timeout, status)
    return st


def lantern_connect_when_up(serial=None):
    """`lantern connect` once lanternd answers: a cleanup step right after a restart."""
    wait_daemon(10)
    return lantern_cmd("connect", serial or SERIAL)


def serves(serial):
    """True if lanternd answers and has (or is starting, retrying, ending) a session on
    `serial`: a helper may run there, so its own settings can't be read now."""
    try:
        st = status()
    except Fail:
        return False
    for phone in st.get("phones", []):
        if phone.get("serial") == serial:
            return phone.get("state") in ("starting", "ready", "retrying", "reconnecting",
                                          "undoing")
    return st.get("serial") == serial and st.get("state") in ("starting", "ready")


def lanternd_settled(st, serial, adb_state, configured):
    """True when lanternd's status `st` no longer moves on its own for phone `serial` (adb says
    `adb_state`; lanternd is pinned to `configured`, its LANTERN_SERIAL, or None): it ignores the
    phone, or the phone is off adb and not starting, or it is on adb, listed as plugged and not
    starting. Right after a restart lanternd lists an attached phone only after its first adb
    poll and may then start a session on it: a baseline read before that races the start."""
    if configured and configured != serial:
        return True
    entry = next((p for p in st.get("phones", []) if p.get("serial") == serial), None)
    if adb_state != "device":
        return not (entry and entry.get("state") == "starting")
    return bool(entry and entry.get("plugged") is True and entry.get("state") != "starting")


def settle(serial=None, timeout=45):
    """After a lanternd (re)start, waits until it is settled on `serial` (`lanternd_settled`,
    polled every 0.5 s); returns the last status. Returns {} at once when lanternd is not
    active (an item stopped it on purpose)."""
    serial = serial or SERIAL
    if systemctl("is-active", UNIT, check_rc=False).strip() != "active":
        return {}
    wait_daemon(15)
    t0 = time.monotonic()
    st = {}
    while True:
        try:
            st = status()
        except Fail:
            st = {}
        else:
            if lanternd_settled(st, serial, adb_state(serial),
                                systemd_env().get("LANTERN_SERIAL")):
                return st
        if time.monotonic() - t0 >= timeout:
            entry = next((p for p in st.get("phones", []) if p.get("serial") == serial), None)
            last = (f"state {entry.get('state')}, plugged {entry.get('plugged')}" if entry
                    else "not listed")
            raise Fail(f"lanternd did not settle on {serial} within {timeout} s: {last}")
        time.sleep(0.5)


def wait_journal(pattern, since, timeout):
    """Polls lanternd's journal since `since` (a `journalctl --since` time) for the regex
    `pattern`; returns (the matched text, seconds). Only the match is returned or printed: a
    journal line may hold more than the item asked for."""
    rx = re.compile(pattern)

    def found():
        text = sh("journalctl", "--user", "-u", UNIT, "--since", since, "--no-pager", "-o",
                  "cat", timeout=30)
        for line in text.splitlines():
            m = rx.search(ANSI.sub("", line))
            if m:
                return m.group(0)
        return None
    return wait_until(f"journal /{pattern}/", timeout, found, interval=1)


def unlock_ok_pattern(serial):
    """The journal regex for phone `serial`'s `unlock result` with ok=true (lanternd logs the
    message, then `serial`, then `ok`)."""
    return rf'unlock result.*\bserial="?{re.escape(serial)}"?\s.*\bok=true\b'


def unplugged_pattern(serial):
    """The journal regex for lanternd's `unplugged (offline past the grace)` for phone
    `serial` (logged when its unplug grace ends; the message, then `serial`)."""
    return rf'unplugged \(offline past the grace\).*\bserial="?{re.escape(serial)}"?(\s|$)'


def wait_ready(timeout=10):
    """Waits until lanternd serves SERIAL's phone."""
    st, secs = wait_until("daemon ready", timeout,
                          lambda: (s := status())["state"] == "ready"
                          and s["serial"] == SERIAL and s)
    return st, secs


def systemd_env():
    """The systemd user manager's environment as a dict."""
    env = {}
    for line in systemctl("show-environment").splitlines():
        if "=" in line:
            k, v = line.split("=", 1)
            env[k] = v
    return env


# Test-only switches of lanternd that the suite sets through `manager_env` and that must never
# outlive a run: never a restore target, and removed by the preflight if a killed run left one.
# The click seam (item 41) comes first (ANY_SENDER); items 24-26 and 33 set the unplug grace to 0,
# which left behind would make a loose cable re-prompt (R19).
TEST_SEAMS = ("LANTERN_TEST_NOTIF_ANY_SENDER",  # notifs::ANY_SENDER_ENV
              "LANTERN_UNPLUG_GRACE_MS",
              # Items 55-60 (AudioRig): lanternd's players and captures use the suite's test sink
              # and source (audio::SINK_SEAM, SOURCE_SEAM), never his real output or microphone.
              "LANTERN_DEBUG_AUDIO_SINK",
              "LANTERN_DEBUG_AUDIO_SOURCE")


class manager_env:
    """Changes the systemd user environment (`set` values, `unset` names) and restarts
    lanternd; on exit puts every changed name back as it was (or unsets it) and restarts
    lanternd again. Each restore step is guarded."""

    def __init__(self, set={}, unset=[]):
        self.set, self.unset = dict(set), list(unset)
        self.saved = {}

    def __enter__(self):
        env = systemd_env()
        # A test seam found set is a leftover of a killed run, never his: its original is
        # always "unset", so it can't become a restore target.
        self.saved = {k: None if k in TEST_SEAMS else env.get(k) for k in [*self.set, *self.unset]}
        try:
            if self.set:
                systemctl("set-environment", *(f"{k}={v}" for k, v in self.set.items()))
            if self.unset:
                systemctl("unset-environment", *self.unset)
            note(f"lanternd environment: set {self.set} unset {self.unset}")
            systemctl("restart", UNIT)
        except BaseException:
            with cleanup_block():
                # A `with` never calls __exit__ when __enter__ raises: put everything back here.
                self.__exit__(*sys.exc_info())
                raise
        return self

    def __exit__(self, *exc):
        with cleanup_block():
            steps = []
            for k, v in self.saved.items():
                if v is None:
                    steps.append((f"unset {k}", lambda k=k: systemctl("unset-environment", k)))
                else:
                    steps.append((f"put back {k}", lambda k=k, v=v: systemctl("set-environment",
                                                                             f"{k}={v}")))
            steps.append(("restart lanternd", lambda: systemctl("restart", UNIT)))
            cleanup(exc[0] is None, *steps)
            return False


def adb_without_path_problem(exists, home):
    """Why item 35 can't run on this PC (None if it can): with PATH=/usr/bin:/bin, lanternd must
    find adb only through the `~/.local/bin` fallback. `exists(path)` checks a path."""
    for path in ("/usr/bin/adb", "/bin/adb"):
        if exists(path):
            return f"{path} exists, so PATH=/usr/bin:/bin finds adb without the fallback"
    local = f"{home}/.local/bin/adb"
    if not exists(local):
        return f"{local} is missing"
    return None


def adb_start_failed(journal_text):
    """True when lanternd's journal text has a failed `adb track-devices` start."""
    return "failed to start adb track-devices" in ANSI.sub("", journal_text)


def attached(devices_text):
    """{serial: state} from `adb devices` output."""
    found = {}
    for line in devices_text.splitlines()[1:]:
        parts = line.split()
        if len(parts) >= 2:
            found[parts[0]] = parts[1]
    return found


def pick_other(devices_text, serial):
    """The only phone other than `serial` that `adb devices` (`devices_text`) lists as
    `device`; Fail (naming them) when there is none or several."""
    others = [s for s, state in attached(devices_text).items()
              if state == "device" and s != serial]
    check(others, f"--pair needs a second phone: none attached besides {serial} "
                  "(or set LANTERN_OTHER_SERIAL)")
    check(len(others) == 1, f"--pair: several other phones attached ({', '.join(others)}); "
                            "set LANTERN_OTHER_SERIAL")
    return others[0]


def adb_state(serial=None):
    """`serial`'s state in `adb devices` (`device`, `offline`, ...), None if not listed."""
    for line in sh("adb", "devices", timeout=10).splitlines()[1:]:
        parts = line.split()
        if len(parts) >= 2 and parts[0] == (serial or SERIAL):
            return parts[1]
    return None


def other_phones():
    """Serials other than SERIAL that `adb devices` lists as `device`."""
    others = []
    for line in sh("adb", "devices", timeout=10).splitlines()[1:]:
        parts = line.split()
        if len(parts) >= 2 and parts[1] == "device" and parts[0] != SERIAL:
            others.append(parts[0])
    return others


NOTIF_LISTENER = "dev.lantern.companion/.Notifs"  # companion::LISTENER
NOTIF_LISTENER_FULL = "dev.lantern.companion/dev.lantern.companion.Notifs"  # as the setting lists it


def _listener_entries(text):
    return [e.strip() for e in (text or "").strip().split(":")]


def notif_listed(text):
    """True if the `enabled_notification_listeners` value `text` holds the companion's listener
    (either form); `null` and an empty value hold nothing."""
    return any(e in (NOTIF_LISTENER, NOTIF_LISTENER_FULL) for e in _listener_entries(text))


def without_listener(text):
    """The `enabled_notification_listeners` value `text` with Lantern's entry (either form)
    removed and every other entry kept, in order; `null` stays `null`."""
    if (text or "").strip() == "null":
        return "null"
    return ":".join(e for e in _listener_entries(text)
                    if e not in (NOTIF_LISTENER, NOTIF_LISTENER_FULL) and e)


def same_list(a, b):
    """Two `enabled_notification_listeners` values are the same list: byte-identical entries in
    order, where an empty value equals `null` (S8: Android writes either for none)."""
    def norm(text):
        text = (text or "").strip()
        return "" if text == "null" else text
    return norm(a) == norm(b)


def notif_listeners(serial=None):
    """`serial`'s `enabled_notification_listeners` of user 0 (the user lanternd's `cmd
    notification` calls target), as read now."""
    return adb("shell", "settings", "--user", "0", "get", "secure",
               "enabled_notification_listeners", serial=serial).strip()


def undo_setup(serial):
    """`lantern undo-setup --serial <serial>` (lanternd must be stopped): its exit code and
    output."""
    try:
        r = subprocess.run([LANTERN, "undo-setup", "--serial", serial], capture_output=True,
                           text=True, timeout=180)
    except subprocess.TimeoutExpired:
        raise Fail("lantern undo-setup: no answer within 180 s")
    return r.returncode, r.stdout + r.stderr


def only_this_phone(item):
    """Items that lift LANTERN_SERIAL would let lanternd serve every plugged phone (connect
    another one through its own rules, or show it notices): refuse while any other phone is
    attached. Called before the item changes anything."""
    others = other_phones()
    check(not others, f"item {item} lifts LANTERN_SERIAL: unplug other phones first "
                      f"({', '.join(others)} attached); run it as its own pass with only "
                      f"{SERIAL} attached")
    note(f"only {SERIAL} attached")


def ask(msg):
    """Prints a step for Sahaj (the controller relays it through chat)."""
    print(f"    >>> {msg}", flush=True)


def replug():
    """Sahaj pulls SERIAL's USB cable and plugs it back in: waits (MANUAL_WAIT each) until the
    phone is off adb (missing or not `device`), then back as `device`. Manual only (--manual):
    `adb reconnect` once left the Xiaomi in a non-adb USB mode (18d1:4e11) until a physical
    replug, so it is never used."""
    check(MANUAL_RUN, "a replug needs Sahaj to pull the cable: run this item with --manual "
                      "(the suite never uses `adb reconnect`)")
    ask(f"Pull {SERIAL}'s USB cable, wait 5 s, then plug it back in "
        f"(waiting up to {MANUAL_WAIT} s).")
    _, secs = wait_until("the phone off adb (cable pulled)", MANUAL_WAIT,
                         lambda: adb_state() != "device", interval=0.2)
    note(f"phone off adb after {secs:.1f} s")
    _, secs = wait_until("the phone back on adb (cable plugged in)", MANUAL_WAIT,
                         lambda: adb_state() == "device", interval=0.2)
    note(f"phone back on adb after {secs:.1f} s")


def device_name(serial=None):
    """The phone's friendly name (Settings > About), else its serial."""
    serial = serial or SERIAL
    return adb("shell", "settings", "get", "global", "device_name", serial=serial).strip() or serial


def device_locked(serial=None):
    """`dumpsys trust`'s current user: True if `deviceLocked=1`, False if 0, None if unread."""
    for line in adb("shell", "dumpsys", "trust", serial=serial).splitlines():
        if "(current)" in line:
            m = re.search(r"deviceLocked=([01])\b", line)
            return m.group(1) == "1" if m else None
    return None


def wait_off_and_back(serial=None):
    """A cable pull and replug by Sahaj, observed (MANUAL_WAIT each): the phone off adb, then
    lanternd idle, then the phone back as `device`."""
    serial = serial or SERIAL
    _, secs = wait_until(f"{serial} off adb (cable pulled)", MANUAL_WAIT,
                         lambda: adb_state(serial) != "device", interval=0.2)
    note(f"phone off adb after {secs:.1f} s")
    secs = wait_idle_unplugged(serial)
    note(f"lanternd idle {secs:.1f} s later")
    wait_back_on_adb(serial)


def wait_idle_unplugged(serial=None):
    """With `serial` unplugged, waits (MANUAL_WAIT) until lanternd is idle; returns the seconds.
    A replug inside lanternd's unplug grace (10 s) keeps it from ever going idle, so the phone
    back on adb as `device` first fails at once instead of waiting out MANUAL_WAIT."""
    serial = serial or SERIAL

    def idle_or_back():
        try:
            if status()["state"] == "idle":
                return "idle"
        except Fail:
            if adb_state(serial) == "device":
                return "back"
            raise
        return "back" if adb_state(serial) == "device" else None
    got, secs = wait_until("lanternd idle", MANUAL_WAIT, idle_or_back, interval=0.5)
    check(got == "idle", f"{serial} plugged back within the unplug grace; redo with the cable "
                         "out at least 15 s")
    return secs


def wait_back_on_adb(serial=None):
    serial = serial or SERIAL
    _, secs = wait_until(f"{serial} back on adb (cable plugged in)", MANUAL_WAIT,
                         lambda: adb_state(serial) == "device", interval=0.2)
    note(f"phone back on adb after {secs:.1f} s")


# --- the session bus's notification traffic, filtered for privacy ---------------------------
#
# `busctl monitor --json=short` sees every app's notifications, one JSON object per message.
# The suite stores (in memory and in LOG_DIR) only what a filter keeps: Lantern's own notices
# or the run's synthetic notifications (by their marker), plus the text-free messages (the
# Notify id reply, CloseNotification, the signals). Any other Notify is kept as its type and
# serial only; every other message, and any line that is not JSON, is dropped as it is read.

NOTIFY_IFACE = "org.freedesktop.Notifications"
NOTIFY_SIG = "susssasa{sv}i"
# (type, member) of each text-free message the monitors keep, with its exact signature.
TEXTLESS = {("signal", "NotificationClosed"): "uu", ("signal", "ActionInvoked"): "us",
            ("signal", "ActivationToken"): "us", ("method_call", "CloseNotification"): "u"}


def parse_monitor_line(line):
    """One `busctl monitor --json=short` line as a dict, None when it is not a JSON object."""
    try:
        msg = json.loads(line)
    except ValueError:
        return None
    return msg if isinstance(msg, dict) else None


def _payload(msg):
    p = msg.get("payload")
    return (p.get("type"), p.get("data")) if isinstance(p, dict) else (None, None)


def textless(msg):
    """A message that can carry no notification text: a NotificationClosed / ActionInvoked /
    ActivationToken signal or a CloseNotification call of the notification interface, with its
    exact signature, or a method_return whose body is one UINT32 (the Notify reply: the id)."""
    kind, member = msg.get("type"), msg.get("member")
    sig, data = _payload(msg)
    if (kind, member) in TEXTLESS:
        return msg.get("interface") == NOTIFY_IFACE and sig == TEXTLESS[(kind, member)]
    if kind == "method_return":
        return sig == "u" and isinstance(data, list) and len(data) == 1
    return False


def notify_args(msg):
    """The arguments of a Notify call (app, replaces, icon, summary, body, actions, hints,
    timeout), else None."""
    if (msg.get("type"), msg.get("member"), msg.get("interface")) != (
            "method_call", "Notify", NOTIFY_IFACE):
        return None
    sig, data = _payload(msg)
    if sig != NOTIFY_SIG or not isinstance(data, list) or len(data) != 8:
        return None
    return data


def keep_lantern(msg):
    """NotifyMonitor's filter: Lantern's own notices (app_name `Lantern`) and text-free ones."""
    args = notify_args(msg)
    return textless(msg) or (args is not None and args[0] == "Lantern")


def keep_marked(msg, marker):
    """NotifyWatch's filter: the run's synthetic notifications (`marker` in the summary) and
    text-free messages."""
    args = notify_args(msg)
    return textless(msg) or (args is not None and isinstance(args[3], str) and marker in args[3])


def monitor_filter(msg, keep):
    """What is stored of one parsed monitor message: the message when `keep` accepts it, a
    Notify that it doesn't as its type and serial only, anything else nothing (None)."""
    if keep(msg):
        return msg
    if msg.get("type") == "method_call" and msg.get("member") == "Notify":
        return {"type": "method_call", "member": "Notify", "cookie": msg.get("cookie"),
                "redacted": True}
    return None


def filter_monitor(lines, keep):
    """(stored messages, number dropped) of `busctl monitor --json=short` output under `keep`."""
    kept, dropped = [], 0
    for line in lines:
        msg = parse_monitor_line(line)
        stored = monitor_filter(msg, keep) if msg is not None else None
        if stored is None:
            dropped += 1
        else:
            kept.append(stored)
    return kept, dropped


class BusWatch:
    """`busctl --user monitor --json=short org.freedesktop.Notifications` read line by line in
    a thread while open. Each line is filtered (`monitor_filter`) before it is stored, in memory
    and in LOG_DIR/notifications-<tag>.log; nothing else is ever stored."""

    def __init__(self, tag, keep):
        self.log = LOG_DIR / f"notifications-{tag}.log"
        self.keep = keep
        self.msgs = []
        self.dropped = 0
        self.lock = threading.Lock()
        self.f = self.p = self.thread = None

    def __enter__(self):
        self.f = open(self.log, "w")
        self.p = subprocess.Popen(["busctl", "--user", "monitor", "--json=short",
                                   "org.freedesktop.Notifications"],
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
                                  encoding="utf-8", errors="replace", bufsize=1)
        self.thread = threading.Thread(target=self._read, daemon=True)
        self.thread.start()
        time.sleep(1)  # the monitor is subscribed
        return self

    def _read(self):
        for line in self.p.stdout:
            self.take(line)

    def take(self, line):
        """Filters one raw monitor line; only what the filter stores reaches memory or the
        log file."""
        msg = parse_monitor_line(line)
        stored = monitor_filter(msg, self.keep) if msg is not None else None
        with self.lock:
            if stored is None:
                self.dropped += 1
                return
            self.msgs.append(stored)
            if self.f:
                self.f.write(json.dumps(stored, ensure_ascii=False) + "\n")
                self.f.flush()

    def __exit__(self, *exc):
        with cleanup_block():
            self.p.terminate()
            try:
                self.p.wait(5)
            except subprocess.TimeoutExpired:
                self.p.kill()
            self.thread.join(5)
            with self.lock:
                self.f.close()
                self.f = None
            note(f"{self.log.name}: kept {len(self.msgs)} messages, dropped {self.dropped} "
                 "(other apps' traffic)")
            return False

    def messages(self):
        with self.lock:
            return list(self.msgs)

    def notifies(self):
        """Every kept Notify call so far as (summary, actions)."""
        return [(c["summary"], c["actions"]) for c in self.calls() if c["member"] == "Notify"]

    def matching(self, summary, since=0):
        return [n for n in self.notifies()[since:] if n[0] == summary]

    def calls(self):
        """`monitor_calls` of the kept messages so far."""
        return monitor_calls(self.messages())

    def signals(self):
        """`monitor_signals` of the kept messages so far."""
        return monitor_signals(self.messages())


class NotifyMonitor(BusWatch):
    """Lantern's own notices (Notify app_name `Lantern`) and the text-free messages, into
    LOG_DIR/notifications-<tag>.log. Callers print only the summaries they match."""

    def __init__(self, tag):
        super().__init__(tag, keep_lantern)


class NotifyWatch(BusWatch):
    """Phone notification items: the run's synthetic notifications (their summary carries
    `marker`) and the text-free messages, into LOG_DIR/notifications-watch-<item>.log."""

    def __init__(self, marker, item):
        super().__init__(f"watch-{item}", lambda msg: keep_marked(msg, marker))


def monitor_calls(msgs):
    """The Notify and CloseNotification calls among stored monitor messages, in order: dicts
    with `member`; a Notify has `app`, `icon`, `replaces`, `summary`, `body`, `actions`, `hints`
    (its string hints) and `id` (the server's reply, None until its method_return is stored); a
    CloseNotification has `id`. A Notify kept as type and serial only is not listed."""
    calls, pending = [], {}
    for msg in msgs:
        args = notify_args(msg)
        sig, data = _payload(msg)
        if args is not None:
            app, replaces, icon, summary, body, actions, hints, _ = args
            call = {"member": "Notify", "app": app, "icon": icon, "replaces": replaces,
                    "summary": summary, "body": body,
                    "actions": [a for a in actions if isinstance(a, str)],
                    "hints": {k: v.get("data") for k, v in (hints or {}).items()
                              if isinstance(v, dict) and v.get("type") == "s"},
                    "id": None}
            calls.append(call)
            pending[(msg.get("sender"), msg.get("cookie"))] = call
        elif msg.get("member") == "CloseNotification" and textless(msg):
            calls.append({"member": "CloseNotification", "id": data[0]})
        elif msg.get("type") == "method_return" and textless(msg):
            call = pending.pop((msg.get("destination"), msg.get("reply_cookie")), None)
            if call is not None:
                call["id"] = data[0]
    return calls


def monitor_signals(msgs):
    """The NotificationClosed (`id`, `reason`) and ActionInvoked (`id`, `action`) signals among
    stored monitor messages, in bus order."""
    out = []
    for msg in msgs:
        if msg.get("type") != "signal" or not textless(msg):
            continue
        _, data = _payload(msg)
        if msg["member"] == "NotificationClosed":
            out.append({"member": "NotificationClosed", "id": data[0], "reason": data[1]})
        elif msg["member"] == "ActionInvoked":
            out.append({"member": "ActionInvoked", "id": data[0], "action": data[1]})
    return out


# --- synthetic phone notifications (items 40-42) -------------------------------------------

POST_NOTIFICATIONS = "android.permission.POST_NOTIFICATIONS"
ANY_SENDER = TEST_SEAMS[0]  # notifs::ANY_SENDER_ENV
MARK_PREFIX = f"lantern-test-{os.getpid()}-"
_MARKS = itertools.count(1)


def new_marker():
    """A fresh marker of this run (`lantern-test-<pid>-<n>`; the companion takes
    `[A-Za-z0-9._-]{1,64}`)."""
    return f"{MARK_PREFIX}{next(_MARKS)}"


def synthetic(marker, item=None):
    """(title, text) of a synthetic test notification: obviously not a real app's. Item 42's
    titles read `Lantern test 42 <marker>`, so the steps printed up front can name them apart
    from items 40 and 41's (`Lantern test <marker>`)."""
    title = f"Lantern test {item} {marker}" if item is not None else f"Lantern test {marker}"
    return title, f"Synthetic text {marker} ✓ <b>&"


def markup_escaped(text):
    """`text` as lanternd puts it in a notification body (`notices::escape_markup`)."""
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def test_notify_command(op, nid, title=None, text=None, marker=None):
    """The phone-shell command line of the companion's shell-only TEST_NOTIFY broadcast, each
    argument quoted (the text has `<`, `&` and spaces)."""
    args = ["am", "broadcast", "--user", "0", "-n", f"{COMPANION}/.LinkReceiver",
            "-a", f"{COMPANION}.TEST_NOTIFY", "--es", "op", op, "--es", "id", str(nid)]
    if op == "post":
        args += ["--es", "title", title, "--es", "text", text, "--es", "marker", marker]
    return " ".join(shlex.quote(a) for a in args)


# {serial: ids} of the suite's test notifications posted and not yet cancelled: the final
# cleanup cancels whatever an item's own cleanup could not.
POSTED = {}


def test_notify(op, nid, title=None, text=None, marker=None, serial=None):
    """Posts (only while the test screen is enabled) or cancels (always) test notification `nid`;
    result 1 required. Tracked in POSTED (a post counts before it is sent, a cancel once it is
    accepted)."""
    ids = POSTED.setdefault(serial or SERIAL, set())
    if op == "post":
        ids.add(nid)
    out = adb("shell", test_notify_command(op, nid, title, text, marker), serial=serial)
    check("result=1" in out, f"TEST_NOTIFY {op} id={nid} refused: {out.strip()}")
    if op == "cancel":
        ids.discard(nid)
    note(f"test notification {op} id={nid}")


def final_notif_cleanup(ids, enable, cancel, disable):
    """The suite's last cleanup of the test screen: test notifications still posted (`ids`,
    e.g. a cancel refused after a new link reset the test screen) are cancelled with the test
    screen enabled again, then the test screen is disabled, each step guarded. Returns the ids
    it could not remove."""
    left = sorted(ids)
    if left:
        try:
            enable()
        except Exception as e:
            print(f"WARNING: could not enable the test screen to cancel {left}: {e}", flush=True)
        else:
            for i in list(left):
                try:
                    cancel(i)
                    left.remove(i)
                except Exception as e:
                    print(f"WARNING: could not cancel test notification {i}: {e}", flush=True)
    try:
        disable()
    except Exception as e:
        print(f"WARNING: could not disable the companion's test screen: {e}", flush=True)
    return left


def proc_cmdlines():
    """{pid: argv} of the processes /proc lets us read."""
    procs = {}
    for d in Path("/proc").iterdir():
        if d.name.isdigit():
            try:
                argv = (d / "cmdline").read_bytes().split(b"\0")
            except OSError:
                continue
            procs[int(d.name)] = [a.decode(errors="replace") for a in argv if a]
    return procs


def click_window_pids(procs, serial):
    """The `lantern open --phone <serial> … <companion>` processes in `procs` ({pid: argv}):
    the windows lanternd's opener started for a notification click (not in Window.every)."""
    found = []
    for pid, argv in sorted(procs.items()):
        if (len(argv) >= 4 and Path(argv[0]).name == "lantern" and argv[1] == "open"
                and argv[-1] == COMPANION and "--phone" in argv
                and argv[argv.index("--phone") + 1:argv.index("--phone") + 2] == [serial]):
            found.append(pid)
    return found


def close_click_windows():
    """The suite's last cleanup after items 41-42: the companion window lanternd opened for a
    click is closed through KWin, and any such `lantern open` still running is terminated."""
    try:
        if companion_windows(status()):
            kwin_on(COMPANION, CLOSE, "lantern_close")
            wait_until("the companion's window gone", 10,
                       lambda: not companion_windows(status()), interval=0.3)
    except Exception as e:
        print(f"WARNING: could not close the companion's window through KWin: {e}", flush=True)
    for pid in click_window_pids(proc_cmdlines(), SERIAL):
        try:
            os.kill(pid, signal.SIGTERM)
            print(f"stopped a click-opened companion window (pid {pid})", flush=True)
        except OSError as e:
            print(f"WARNING: could not stop pid {pid}: {e}", flush=True)


def post_granted(dumpsys_text):
    """Whether `dumpsys package` text grants POST_NOTIFICATIONS to user 0: True/False, None when
    the package isn't there."""
    if "Package [" not in dumpsys_text and "User 0:" not in dumpsys_text:
        return None
    user = None
    for line in dumpsys_text.splitlines():
        m = re.match(r"\s*User (\d+):", line)
        if m:
            user = m.group(1)
        elif user == "0" and f"{POST_NOTIFICATIONS}: granted=" in line:
            return f"{POST_NOTIFICATIONS}: granted=true" in line
    return False


def suite_state_file():
    """The suite's own state (never lanternd's state dir): originals the run sheet's final
    restore puts back."""
    base = os.environ.get("XDG_STATE_HOME") or str(Path.home() / ".local" / "state")
    return Path(base) / "lantern-device-test" / "state.json"


def write_suite_state(path, state):
    """Writes the suite's state file atomically: a temp file in the same directory, fsync, then
    os.replace, all inside cleanup_block() (a SIGTERM/SIGHUP is held across it), so an
    interrupted write leaves the old file whole and no temp file behind."""
    with cleanup_block():
        path.parent.mkdir(parents=True, exist_ok=True)
        fd, tmp = tempfile.mkstemp(dir=path.parent, prefix=f".{path.name}.", suffix=".tmp")
        done = False
        try:
            with os.fdopen(fd, "w") as f:
                f.write(json.dumps(state, indent=1) + "\n")
                f.flush()
                os.fsync(f.fileno())
            os.replace(tmp, path)
            done = True
        finally:
            with cleanup_block():
                if not done:
                    try:
                        os.unlink(tmp)
                    except OSError:
                        pass


def record_original(state, serial, granted):
    """`state` with `serial`'s original POST_NOTIFICATIONS grant, unless one is recorded: the
    first item's read is the original, a later item's read is the suite's own grant."""
    state = dict(state)
    originals = dict(state.get("post_notifications", {}))
    originals.setdefault(serial, granted)
    state["post_notifications"] = originals
    return state


def post_permission(serial=None):
    """Grants the companion POST_NOTIFICATIONS (its TEST_NOTIFY posts need it) and returns
    whether it was granted before. The original is recorded in the suite's state file first.
    No item revokes it (R8: a revoke kills the companion's process mid-session); the run
    sheet's final restore does, where it was not granted before. A state file that can't be
    used (unreadable, not JSON, a bad shape) is never treated as empty: that would record the
    suite's own earlier grant as the original. It fails first, nothing read or granted (W4)."""
    serial = serial or SERIAL
    path = suite_state_file()
    state, why = read_suite_state(path)
    if state is None:
        raise Fail(f"cannot use the suite state file {path}: {why}; nothing granted")
    granted = post_granted(adb("shell", "dumpsys", "package", COMPANION, serial=serial)) is True
    write_suite_state(path, record_original(state, serial, granted))
    if not granted:
        adb("shell", "pm", "grant", "--user", "0", COMPANION, POST_NOTIFICATIONS, serial=serial)
        now = post_granted(adb("shell", "dumpsys", "package", COMPANION, serial=serial))
        check(now is True, f"{POST_NOTIFICATIONS} still not granted after pm grant")
    note(f"{POST_NOTIFICATIONS}: " + ("granted already" if granted else
                                      f"granted now (original recorded in {path})"))
    return granted


def notif_cleanup_steps(restore, windows, ids, cancel, screen_off):
    """The phone notification items' cleanup, in order, each step guarded by `cleanup`: his
    state first (`restore`), then the windows, then each test notification cancelled (only
    possible while the test screen is enabled), then the test screen disabled."""
    return [*restore, *windows,
            *((f"cancel test notification {i}", lambda i=i: cancel(i)) for i in ids),
            ("disable the test screen", screen_off)]


def companion_windows(st, serial=None):
    """`lantern status` windows of the companion on `serial` (default SERIAL)."""
    serial = serial or SERIAL
    return [w for w in st.get("windows", [])
            if w.get("pkg") == COMPANION and w.get("phone", serial) == serial]


def notif_markers(since, marker, serial=None):
    """The `display` of each `LanternTest: notif=<marker> display=<d>` line since `since`."""
    return [m.group(1) for _, line in logcat_since(since, ["LanternTest"], serial=serial)
            if (m := re.fullmatch(rf"notif={re.escape(marker)} display=(\d+)", line))]


def wait_notify(mon, summary, timeout, body_has=None):
    """The first Notify titled `summary` (and, with `body_has`, whose body holds it) that has
    its id, within `timeout`."""
    def found():
        return next((c for c in mon.calls() if c["member"] == "Notify"
                     and c["summary"] == summary and c["id"] is not None
                     and (body_has is None or body_has in c["body"])), None)
    call, secs = wait_until(f"Notify {summary!r}", timeout, found, interval=0.2)
    note(f"Notify id={call['id']} replaces={call['replaces']} within {secs:.1f} s")
    return call


def never_notified(mon, marker, when):
    """No kept Notify so far carries `marker` (`when` says at which point it was checked)."""
    got = [c for c in mon.calls() if c["member"] == "Notify" and marker in c["summary"]]
    check(not got, f"a Notify for {marker} arrived ({when})")


def assert_no_notify(mon, marker, quiet):
    """No Notify carrying `marker` for `quiet` seconds."""
    time.sleep(quiet)
    never_notified(mon, marker, f"within {quiet} s")


def wait_closed(mon, nid, timeout):
    _, secs = wait_until(f"CloseNotification({nid})", timeout, lambda: [
        c for c in mon.calls() if c["member"] == "CloseNotification" and c["id"] == nid],
        interval=0.2)
    note(f"CloseNotification({nid}) within {secs:.1f} s")


def click_seen(signals, nid):
    """How notification `nid`'s click stands in the bus-ordered `signals`: "clicked" once an
    ActionInvoked for it is seen, "dismissed" when a NotificationClosed with reason 2 came
    before any ActionInvoked (he closed it), else None. A close after the ActionInvoked is the
    normal end of a click, whatever its reason."""
    for x in signals:
        if x["id"] != nid:
            continue
        if x["member"] == "ActionInvoked":
            return "clicked"
        if x["member"] == "NotificationClosed" and x["reason"] == 2:
            return "dismissed"
    return None


def real_click_check(signals, nid, clicks, fired):
    """Item 42 A's polled predicate: the displays `fired()` logged (`notif=<marker>`) once the
    click was seen on the bus (ActionInvoked for `nid`), else None. Ends the item at once (Abort)
    when he dismissed the notification before any click, or lanternd's journal (`clicks()`: (pkg,
    token) pairs) shows a click for another package."""
    seen = click_seen(signals, nid)
    abort_if(seen == "dismissed", "the notification was dismissed (closed, reason 2) before "
                                  "any click: click it, don't close it")
    other = [c for c in clicks() if c[0] != COMPANION]
    abort_if(other, f"a click for another package reached lanternd: {[c[0] for c in other]}")
    if seen != "clicked":
        return None
    return fired() or None


CLOSE_REASONS = {1: "expired", 2: "dismissed", 3: "closed by a call", 4: "undefined"}
HISTORY_WAIT = 600  # s: item 42 B waits at most this long for its observation
FIRE_GRACE = 30  # s: after a click seen on the bus, how long item 42 B waits for `notif=`


def close_reasons(signals, nid):
    """Notification `nid`'s NotificationClosed reasons, labelled, split at its first
    ActionInvoked: (before the click, after it)."""
    before, after, clicked = [], [], False
    for x in signals:
        if x["id"] != nid:
            continue
        if x["member"] == "ActionInvoked":
            clicked = True
        elif x["member"] == "NotificationClosed":
            label = CLOSE_REASONS.get(x["reason"], f"reason {x['reason']}")
            (after if clicked else before).append(label)
    return before, after


def history_observation(signals, nid, fired, since_click):
    """Item 42 B's observation once it is known, else None: "fired" (its `notif=` logged),
    "dismissed before any click", or "clicked, nothing fired within FIRE_GRACE s" (`since_click`:
    seconds since its ActionInvoked was first seen, None before)."""
    if fired:
        return "fired"
    seen = click_seen(signals, nid)
    if seen == "dismissed":
        return "dismissed before any click"
    if seen == "clicked" and since_click is not None and since_click > FIRE_GRACE:
        return f"clicked, nothing fired within {FIRE_GRACE} s"
    return None


def wait_active(app_id, timeout=10, interval=0.5):
    """Waits (up to `timeout` s) until KWin's active window is `app_id`: a window activated with
    a click's token can trail the click's `notif=` line."""
    seen = []

    def active():
        out = kwin(ACTIVE, "lantern_active")
        seen[:] = out
        return out == [f"active={app_id}"] and app_id
    try:
        got, secs = wait_until(f"the active window {app_id}", timeout, active, interval=interval)
    except Abort:
        raise
    except Fail as e:
        raise Fail(f"{e}; the active window is {seen}") from None
    note(f"active window {app_id} ({secs:.1f} s)")
    return got


def parse_inhibited(out):
    """`busctl get-property … Inhibited` output: True/False, None when unreadable."""
    m = re.match(r"\s*b (true|false)\s*$", out or "")
    return (m.group(1) == "true") if m else None


def do_not_disturb():
    """Whether the notification server inhibits popups (Do Not Disturb): True/False, None when
    the property can't be read (a server without it)."""
    try:
        return parse_inhibited(sh("busctl", "--user", "get-property", NOTIFY_IFACE,
                                  "/org/freedesktop/Notifications", NOTIFY_IFACE, "Inhibited",
                                  timeout=10, check_rc=False))
    except (Fail, OSError, subprocess.TimeoutExpired):
        return None


def click_action(nid):
    """The test seam's click (lanternd runs with LANTERN_TEST_NOTIF_ANY_SENDER=1): an
    ActionInvoked(nid, "default") emitted from the suite's own connection."""
    sh("busctl", "--user", "emit", "/org/freedesktop/Notifications",
       "org.freedesktop.Notifications", "ActionInvoked", "us", "--", str(nid), "default")
    note(f"ActionInvoked({nid}, default) emitted")


def real_bus_only(item):
    """Items 40-42 watch the real session bus and lanternd's notifications on the real desktop:
    no `--nested` equivalent."""
    check(not NESTED, f"item {item} needs the real session bus and desktop (lanternd shows phone "
                      "notifications there): run it without --nested")


def tray_name():
    """lanternd's StatusNotifierItem bus name (take it after any lanternd restart)."""
    pid = systemctl("show", "-p", "MainPID", "--value", UNIT).strip()
    check(pid not in ("", "0"), f"{UNIT} is not running")
    return f"org.kde.StatusNotifierItem-{pid}-1"


def tray_rows(name):
    """The tray menu's top-level rows: {id: (label, toggle-state or None)}."""
    out = sh("busctl", "--user", "--json=short", "call", name, "/MenuBar",
             "com.canonical.dbusmenu", "GetLayout", "iias", "--", "0", "-1", "0")
    _, (_, _, children) = json.loads(out)["data"]
    found = {}
    for child in children:
        cid, props, _ = child["data"]
        found[cid] = (props.get("label", {}).get("data", ""),
                      props.get("toggle-state", {}).get("data"))
    return found


def tray_click(name, cid):
    sh("busctl", "--user", "call", name, "/MenuBar", "com.canonical.dbusmenu", "Event",
       "isvu", "--", str(cid), "clicked", "i", "0", "0")


def remember_click(name, cid):
    """The one place that clicks a "Remember <phone>'s PIN" row (tray `name`, row `cid`).
    A dbusmenu click is a toggle, so its command must never reach any output (rule (k)): a
    failure or a timeout becomes a Fail that says only what failed and how (exit status or
    "timed out"), with no argument vector, no stderr and no chained exception."""
    args = ["busctl", "--user", "call", name, "/MenuBar", "com.canonical.dbusmenu", "Event",
            "isvu", "--", str(cid), "clicked", "i", "0", "0"]
    try:
        r = subprocess.run(args, capture_output=True, text=True, timeout=20,
                           encoding="utf-8", errors="replace")
    except subprocess.TimeoutExpired:
        raise Fail("clicking the Remember row timed out") from None
    except OSError as e:
        raise Fail(f"clicking the Remember row failed ({type(e).__name__})") from None
    if r.returncode != 0:
        raise Fail(f"clicking the Remember row failed (exit {r.returncode})")


def tray_phone_row(name, device):
    """(row id, rows) of the checkmark row named `device` (ids 100n), else None."""
    want = device.replace("_", "__")  # dbusmenu escapes mnemonics
    r = tray_rows(name)
    ids = [cid for cid, (label, toggle) in r.items()
           if label == want and toggle is not None and cid >= 100 and cid % 100 == 0]
    return (ids[0], r) if ids else None


def remember_row(rows, row, device):
    """(id, toggle-state) of the phone's "Remember <device>'s PIN" checkmark row (`row` + 3,
    `row` being the phone's row 100n) in `rows` (tray_rows' dict), else None. Pure."""
    want = f"Remember {device}'s PIN".replace("_", "__")  # dbusmenu escapes mnemonics
    label, toggle = rows.get(row + 3, ("", None))
    return (row + 3, toggle) if label == want and toggle is not None else None


# --- the saved PIN (item 43) ------------------------------------------------------------------
# Only three read-only calls ever reach the desktop's Secret Service (KDE Wallet), as lanternd
# makes them: `ReadAlias("default")` for the default collection's path (`/`: none), that
# collection's `Locked` property, and `SearchItems`, which answers item paths. The suite never
# reads a secret and never monitors the Secret Service.
WALLET = "org.freedesktop.secrets"
WALLET_SERVICE_PATH = "/org/freedesktop/secrets"
WALLET_SERVICE = "org.freedesktop.Secret.Service"
# Item 43: the phone name whose "Remember <phone>'s PIN" row the suite switched on, until its
# cleanup has seen the row off and no wallet item left; the final cleanup's backstop then checks
# again and reports, in words, anything still there.
REMEMBER_ON = None
# Item 43: that row's tray id when last seen.
REMEMBER_ID = 103
# Item 43: how often the cleanup tries to read the tray and switch the row off, REMEMBER_PAUSE
# s apart.
REMEMBER_TRIES = 15
REMEMBER_PAUSE = 2
# Item 43: s the cleanup waits for the record's keys to be as found.
RECORD_WAIT = 15
# Item 43: s of quiet after an attempt's result before its "no notice" check.
QUIET = 3


def parse_search_items(out):
    """`busctl --json=short call … SearchItems` output: the number of unlocked plus locked item
    paths; None for anything else (not JSON, or not two lists of paths)."""
    try:
        doc = json.loads(out)
    except (TypeError, ValueError):
        return None
    if not isinstance(doc, dict) or doc.get("type") != "aoao":
        return None
    data = doc.get("data")
    if not (isinstance(data, list) and len(data) == 2
            and all(isinstance(d, list) and all(isinstance(p, str) for p in d) for d in data)):
        return None
    return len(data[0]) + len(data[1])


def parse_bool_property(out):
    """`busctl --json=short get-property` output of a boolean: True/False, None otherwise."""
    try:
        doc = json.loads(out)
    except (TypeError, ValueError):
        return None
    if isinstance(doc, dict) and doc.get("type") == "b" and isinstance(doc.get("data"), bool):
        return doc["data"]
    return None


def wallet_collection():
    """The default collection's object path, resolved as lanternd does (`ReadAlias("default")`
    on the Secret Service): `/` when there is none, None when unreadable."""
    try:
        out = sh("busctl", "--user", "--auto-start=no", "--json=short", "call", WALLET,
                 WALLET_SERVICE_PATH, WALLET_SERVICE, "ReadAlias", "s", "default", timeout=10)
    except (Fail, OSError, subprocess.TimeoutExpired):
        return None
    try:
        doc = json.loads(out)
    except (TypeError, ValueError):
        return None
    if not (isinstance(doc, dict) and doc.get("type") == "o"):
        return None
    data = doc.get("data")
    # busctl's JSON for a method call carries its out-arguments as a list (a one-element list of the path).
    if isinstance(data, list) and len(data) == 1:
        data = data[0]
    return data if isinstance(data, str) else None


def wallet_locked(collection):
    """`Locked` of the collection at `collection` (from `wallet_collection`): True/False, None
    when unreadable (no service, a bus error, a timeout). Read before any SearchItems."""
    try:
        return parse_bool_property(sh(
            "busctl", "--user", "--auto-start=no", "--json=short", "get-property", WALLET,
            collection,
            "org.freedesktop.Secret.Collection", "Locked", timeout=10))
    except (Fail, OSError, subprocess.TimeoutExpired):
        return None


def wallet_open():
    """Refuses (Fail) unless the default collection resolves (`ReadAlias`) and reads unlocked,
    as lanternd checks before any search."""
    collection = wallet_collection()
    check(collection is not None, "KDE Wallet's default collection is unreadable (no Secret "
                                  "Service answering ReadAlias?)")
    check(collection != "/", "no default wallet: KDE Wallet has no default collection")
    locked = wallet_locked(collection)
    check(locked is not True, "KDE Wallet is locked: open it, or the item only shows the fallback")
    check(locked is False, "KDE Wallet's Locked property is unreadable (no Secret Service "
                           "answering?)")


def wallet_count(serial=None):
    """How many Secret Service items carry Lantern's attributes for `serial` (default SERIAL):
    paths only, never a secret. `SearchItems` on the service (every collection; lanternd
    searches the default collection only, design A20); with the wallet read open first where
    it may have closed (`wallet_count_if_open`)."""
    out = sh("busctl", "--user", "--auto-start=no", "--json=short", "call", WALLET,
             WALLET_SERVICE_PATH, WALLET_SERVICE, "SearchItems", "a{ss}", "--", "2",
             "application", "lantern", "serial", serial or SERIAL, timeout=10)
    n = parse_search_items(out)
    check(n is not None, "SearchItems: an answer the suite can't read")
    return n


def wallet_count_if_open(serial=None):
    """`wallet_count`, only after the default collection reads unlocked (rule (r)): a closed
    wallet is never searched (whether KDE Wallet shows a dialog for that is not known). Raises
    Fail, in words, when it is locked or unreadable."""
    collection = wallet_collection()
    check(collection is not None, "its default collection is unreadable")
    check(collection != "/", "no default wallet")
    locked = wallet_locked(collection)
    check(locked is not True, "it is locked")
    check(locked is False, "its Locked property is unreadable")
    return wallet_count(serial)


def phone_label(serial=None):
    """The phone's name as Lantern shows it: its device record's `name`, else `lantern
    status`'s, else its serial (never a literal)."""
    serial = serial or SERIAL
    name = device_record(serial).get("name")
    if not name:
        try:
            name = phone_status(serial).get("name")
        except Fail:
            name = None
    return name or serial


def journal_now():
    """A `journalctl --since` time for now."""
    return datetime.now().strftime("%Y-%m-%d %H:%M:%S")


def journal_lines(since):
    """lanternd's journal lines since `since`, oldest first, colour codes removed."""
    return [ANSI.sub("", l) for l in sh(
        "journalctl", "--user", "-u", UNIT, "--since", since, "--no-pager", "-o", "cat",
        timeout=30).splitlines()]


def forgotten_pattern(serial=None):
    """The journal regex for lanternd's `saved PIN: forgotten` for phone `serial`."""
    return rf'saved PIN: forgotten.*\bserial="?{re.escape(serial or SERIAL)}"?(\s|$)'


def remember_off(name, cid=103):
    """Switches the phone's "Remember <name>'s PIN" row (tray id `cid` when last seen) off
    through the tray: the tray is read again (lanternd may be restarting) up to REMEMBER_TRIES
    times, REMEMBER_PAUSE s apart, and the row found by its label. Returns True when it clicked
    the row, False when it was already off. Raises Fail (in words, never a command: a dbusmenu
    click is a toggle) when it never read off."""
    last, clicked = None, False
    for n in range(REMEMBER_TRIES):
        if n:
            time.sleep(REMEMBER_PAUSE)
        try:
            wait_daemon(10)
            tray = tray_name()
            found = tray_phone_row(tray, name)
            check(found is not None, f"no checkmark row {name!r} in the tray")
            row, rows = found
            remember = remember_row(rows, row, name)
            check(remember is not None, f"no Remember row for {name}")
            if remember[1] == 0:
                return clicked
            remember_click(tray, remember[0])
            clicked = True
        except Fail as e:
            last = e
    raise Fail(f"the Remember row for {name} did not read off within {REMEMBER_TRIES} tries "
               f"({last})")


def off_adb():
    """Whether SERIAL is known to be off adb (unknown counts as on)."""
    try:
        return adb_state() != "device"
    except (Fail, OSError, subprocess.TimeoutExpired):
        return False


def saved_pin_backstop():
    """The final cleanup's item-43 step, before its restart: with REMEMBER_ON set (the item
    switched the row on and never saw it off with no item left), switches the row off, waits
    (bounded) for lanternd's delete to be confirmed, then counts wallet items. Returns the lines
    that say, in words, what is left and what removes it (empty: nothing); never a command."""
    global REMEMBER_ON
    name = REMEMBER_ON
    if name is None:
        return []
    REMEMBER_ON = None
    plug = (f" Plug {name} in first: its row is not listed while it is off adb."
            if off_adb() else "")
    since = journal_now()
    try:
        clicked = remember_off(name, REMEMBER_ID)
    except Fail:
        return [f"\"Remember {name}'s PIN\" is still on: untick it in Lantern's tray menu."
                + plug]
    if clicked:
        note(f"final cleanup: \"Remember {name}'s PIN\" is off now")
        try:
            # The click only asks lanternd to delete; its task does it (an attempt in flight
            # holds it, 60 s at most). A restart before that would leave it owed.
            wait_journal(forgotten_pattern(), since, 75)
        except Fail:
            pass
    try:
        n = wallet_count_if_open()
    except Fail as e:
        return [f"KDE Wallet unreadable ({e}): a saved PIN for {name} may still be there."]
    if n:
        return [f"A saved PIN for {name} is still in KDE Wallet: lanternd deletes it at "
                f"{name}'s next connection, or tick and untick \"Remember {name}'s PIN\" in "
                "Lantern's tray menu once." + plug]
    return []


def clipboard_sync_from(text):
    """`clipboard_sync` from settings.toml's text (None: no file): on unless set false."""
    return not re.search(r"(?m)^\s*clipboard_sync\s*=\s*false\s*(#.*)?$", text or "")


def attempt_in_flight(lines):
    """lanternd journal lines (oldest first): whether the last `saved PIN: handed to the
    session` has no `unlock result` after it (a restart now would forget the PIN by design)."""
    handed = result = -1
    for n, line in enumerate(lines):
        if "saved PIN: handed to the session" in line:
            handed = n
        if "unlock result" in line:
            result = n
    return handed > result


UNLOCK_NOTICES = ("Unlock your ", "Couldn't unlock ", "That PIN didn't unlock ",
                  "The saved PIN didn't unlock ")


def edit_settings(saved_file, key, value):
    """Writes settings.toml as `saved_file` (bytes or None) with `key = value` instead of any
    line setting `key`."""
    path = settings_file()
    text = (saved_file or b"").decode(errors="replace")
    lines = [l for l in text.splitlines() if not re.match(rf"\s*{key}\s*=", l)]
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines + [f"{key} = {value}"]) + "\n")


class Window:
    """One `lantern open <pkg>` process, stderr logged to a file."""

    every = []  # all windows started, so the suite can kill whatever is left on any exit

    def __init__(self, pkg, tag, debug_input=None, phone=None):
        Window.every.append(self)
        self.pkg = pkg
        self.log = LOG_DIR / f"{tag}.log"
        env = dict(os.environ, LANTERN_LOG="info", NO_COLOR="1")
        if NESTED:
            # The real XDG_RUNTIME_DIR (lanternd's socket), the nested compositor by absolute
            # path, and no DISPLAY, so a window can never fall back onto the real desktop.
            env["WAYLAND_DISPLAY"] = NESTED.socket_path
            env.pop("DISPLAY", None)
        if debug_input:
            env["LANTERN_DEBUG_INPUT"] = debug_input
        self.f = open(self.log, "w")
        args = [LANTERN, "open"] + (["--phone", phone] if phone else []) + [pkg]
        self.p = subprocess.Popen(args, stdout=self.f, stderr=self.f, env=env)

    def lines(self):
        return [ANSI.sub("", l) for l in self.log.read_text(errors="replace").splitlines()]

    def find(self, event, after=None):
        """Log lines whose message is `event`, as (utc_ts, {field: value})."""
        out = []
        for line in self.lines():
            m = re.match(r"(\S+Z)\s+\w+\s+\S+: (\w[\w ;-]*?)((?: \w+=\S+)*)$", line)
            if not m or m.group(2) != event:
                continue
            ts = datetime.fromisoformat(m.group(1).replace("Z", "+00:00")).timestamp()
            if after is not None and ts < after:
                continue
            fields = dict(kv.split("=", 1) for kv in m.group(3).split())
            out.append((ts, fields))
        return out

    def wait_exit(self, timeout):
        try:
            return self.p.wait(timeout)
        except subprocess.TimeoutExpired:
            raise Fail(f"{self.pkg} window still running after {timeout} s")

    def kill(self):
        if self.p.poll() is None:
            self.p.terminate()
            try:
                self.p.wait(3)
            except subprocess.TimeoutExpired:
                self.p.kill()
                self.p.wait(3)
        self.f.close()


# --- phone readbacks -----------------------------------------------------------------------

def lantern_displays(serial=None):
    out = adb("shell", "cmd", "display", "get-displays", serial=serial)
    return re.findall(r'Display id (\d+): DisplayInfo\{"(lantern-[^"]*)"', out)


def display_ids(serial=None):
    return re.findall(r"Display id (\d+):", adb("shell", "cmd", "display", "get-displays",
                                                  serial=serial))


def tasks_off_display0(pkg):
    """Task lines for `pkg` in root tasks on any display other than 0."""
    found, display = [], None
    for line in adb("shell", "am", "stack", "list").splitlines():
        m = re.match(r"RootTask id=\d+ .*displayId=(\d+)", line)
        if m:
            display = m.group(1)
        elif display not in (None, "0") and re.search(rf"taskId=\d+: {re.escape(pkg)}/", line):
            found.append(f"display {display}: {line.strip()}")
    return found


def parse_wakefulness(text):
    """`mWakefulness=` from `dumpsys power` (Awake, Asleep, Dozing, Dreaming), else "?"."""
    m = re.search(r"^\s*mWakefulness=(\w+)\s*$", text, re.M)
    return m.group(1) if m else "?"


def phone_state(serial=None):
    serial = serial or SERIAL

    def a(*args):
        return adb(*args, serial=serial)
    panel = re.findall(r"powerMode=(\w+)", a("shell", "dumpsys", "SurfaceFlinger", "--displays"))
    forwards = [l for l in sh("adb", "-s", serial, "forward", "--list", timeout=10).splitlines()
                if l.startswith(serial + " ") and "lantern" in l]
    helpers = a("shell", "pgrep -f 'dev[.]lantern[.]helper' || true").split()
    return {
        "stay_on": a("shell", "settings", "get", "global", "stay_on_while_plugged_in").strip(),
        "ime": a("shell", "settings", "get", "secure", "default_input_method").strip(),
        "imes": a("shell", "settings", "get", "secure", "enabled_input_methods").strip(),
        "panel": panel[0] if panel else "?",
        "wakefulness": parse_wakefulness(a("shell", "dumpsys", "power")),
        "displays": display_ids(serial),
        "forwards": forwards,
        "helper_pids": helpers,
        # The session journal exists exactly while a session is live (or after one nothing
        # could restore).
        "journal": a("shell", f"ls {JOURNAL} 2>/dev/null || true").strip() == JOURNAL,
    }


SLEEPING = ("Asleep", "Dozing", "Dreaming")  # `mWakefulness` values of a phone gone to sleep


def panel_released(st):
    """The panel as no session leaves it: on, or off because the phone went to sleep on its
    own (its screen timeout can pass while Sahaj answers through chat). An unread or unknown
    wakefulness with the panel off is not released."""
    return st["panel"] == "On" or st.get("wakefulness") in SLEEPING


def held_by(st):
    """Why `st` is not released (empty when it is): one reason per check, with the raw values."""
    why = []
    if not panel_released(st):
        why.append(f"panel {st['panel']} with wakefulness {st.get('wakefulness')!r} "
                   f"(released only when On, or Off and {'/'.join(SLEEPING)})")
    if st["displays"] != ["0"]:
        why.append(f"displays {st['displays']}")
    if st["forwards"]:
        why.append(f"forwards {st['forwards']}")
    if st["helper_pids"]:
        why.append(f"helper pids {st['helper_pids']}")
    return why


def released(st):
    """No session on the phone (the guard, which restores the setting, has exited too)."""
    return not held_by(st)


def asleep_note(st):
    """For an item log: says so when `st` counts as released only because the phone sleeps."""
    if st["panel"] != "On" and st.get("wakefulness") in SLEEPING:
        return f" (released only because the phone is {st['wakefulness']}: panel {st['panel']})"
    return ""


def wait_phone(what, timeout, want, serial=None):
    """Polls `phone_state(serial)` until `want(state)`; returns (state, seconds). A timeout
    names why the last state was not released (`held_by`), with its raw values."""
    seen = {}

    def poll():
        st = seen["st"] = phone_state(serial)
        return want(st) and st
    try:
        return wait_until(what, timeout, poll, interval=0.2)
    except Fail as e:
        st = seen.get("st")
        why = held_by(st) if st else []
        raise Fail(f"{e}; last state: {'; '.join(why) or st}") from None


def restored(st, serial=None):
    """Released, and the phone's own values back (`baseline(serial)`), no session journal."""
    base = baseline(serial)
    return (released(st) and st["stay_on"] == base["stay_on"] and st["ime"] == base["ime"]
            and st["imes"] == base["imes"] and not st["journal"])


def read_baseline(serial=None):
    """Reads `serial`'s own stay-awake and keyboard values (the restore targets) into BASELINES
    with no session on that phone: stops lanternd only when it serves `serial` (and leaves it
    stopped; returns True then), and requires the phone released."""
    serial = serial or SERIAL
    settle(serial)
    stopped = serves(serial)
    if stopped:
        systemctl("stop", UNIT)
    st, _ = wait_phone(f"{serial} released" + (" after stop" if stopped else ""), 20, released,
                       serial)
    stay_on = st["stay_on"]
    if serial == SERIAL and os.environ.get("LANTERN_STAY_ON_RESTORED"):
        stay_on = os.environ["LANTERN_STAY_ON_RESTORED"]
    base = BASELINES.setdefault(serial, {"stay_on": stay_on, "ime": st["ime"],
                                         "imes": st["imes"]})
    note(f"baseline of {serial}" + (" with lanternd stopped" if stopped else "") +
         f": stay_on={st['stay_on']} ime={st['ime']} imes={st['imes']} (restore targets: "
         f"{base['stay_on']}, {base['ime']}, {base['imes']})" + asleep_note(st))
    check(LANTERN_IME not in str(base["ime"]) and LANTERN_IME not in str(base["imes"]),
          f"the Lantern keyboard is still selected or enabled on {serial} with no session: {st}")
    return stopped


def baseline(serial=None):
    """`serial`'s own values a session must restore: {stay_on, ime, imes}. Read once
    (`read_baseline`); if that stopped lanternd it is started again and must answer; a phone
    it then doesn't serve (switched off, waiting, a lifted LANTERN_SERIAL) is noted, not a
    failure: the item checks what it needs. Take it at an item's start."""
    serial = serial or SERIAL
    if serial not in BASELINES:
        stopped = False
        try:
            stopped = read_baseline(serial)
        finally:
            with cleanup_block():
                if stopped:
                    systemctl("start", UNIT)
        if stopped:
            wait_daemon(15)
            if serial == SERIAL:
                try:
                    wait_ready(15)
                except Fail as e:
                    note(f"after the baseline lanternd answers but does not serve {SERIAL}: {e}")
    return dict(BASELINES[serial])


def stay_on_baseline():
    return baseline()["stay_on"]


def phone_now(serial=None):
    """The phone's clock (epoch seconds), for reading logcat from a point on."""
    return int(adb("shell", "date +%s", serial=serial).strip())


def phone_ms_of(out):
    """Epoch seconds with ms from a `date +%s%3N` output (13 digits), or None (a `date` that
    doesn't know %3N)."""
    out = (out or "").strip()
    return int(out) / 1000 if re.fullmatch(r"\d{13}", out) else None


def phone_now_ms(serial=None):
    """The phone's clock (epoch seconds, ms precision; whole seconds if its `date` has no %3N),
    the zero of item 50's timeline (logcat -v epoch times are ms too)."""
    at = phone_ms_of(adb("shell", "date +%s%3N", serial=serial))
    return at if at is not None else float(phone_now(serial))


def logcat_since(since, tags, serial=None):
    """`(epoch, message)` for the given logcat tags, at or after phone time `since`."""
    out = []
    for line in adb("logcat", "-d", "-v", "epoch", "-s", *tags, timeout=30,
                    serial=serial).splitlines():
        m = re.match(r"\s*(\d+\.\d+)\s+\d+\s+\d+\s+\w\s+(\S+)\s*: (.*)$", line)
        if m and float(m.group(1)) >= since:
            out.append((float(m.group(1)), m.group(3)))
    return out


def enabled_components(imes):
    """The components (before any `;subtype`) of an `enabled_input_methods` value, in order;
    `settings get` prints `null` for an absent key."""
    if not imes or imes == "null":
        return []
    return [e.split(";", 1)[0] for e in imes.split(":") if e]


def journal_entry(journal_json, ns, key):
    """The `{ns, key, orig, set}` entry of a v2 session journal's text, or None."""
    for e in json.loads(journal_json).get("entries", []):
        if e.get("ns") == ns and e.get("key") == key:
            return e
    return None


def lantern_first(imes):
    """`imes` (the phone's own enabled list) with the Lantern keyboard put first: the same
    entries as the session's value, in another order, so the restore sees a changed list."""
    return LANTERN_IME if not enabled_components(imes) else f"{LANTERN_IME}:{imes}"


def test_activity(on, serial=None):
    """Enables (or returns to disabled) the companion's test screen on `serial` (default
    SERIAL) via its shell-only TEST_ACTIVITY broadcast; the shell may not `pm enable` another
    package's component."""
    out = adb("shell", "am", "broadcast", "--user", "0", "-n", f"{COMPANION}/.LinkReceiver",
              "-a", f"{COMPANION}.TEST_ACTIVITY", "--es", "enabled", "true" if on else "false",
              serial=serial)
    check("result=1" in out, f"TEST_ACTIVITY enabled={on}: {out.strip()}")


def test_activity_listed(serial=None):
    out = adb("shell", "pm", "query-activities", "--user", "0", "-a", "android.intent.action.MAIN",
              "-c", "android.intent.category.LAUNCHER", COMPANION, serial=serial)
    return "TestActivity" in out


def applications_dir():
    data = os.environ.get("XDG_DATA_HOME", "")
    return (Path(data) if data.startswith("/") else Path.home() / ".local/share") / "applications"


def menus_dir():
    """The merged menu files (`catalog::Dirs::menus`)."""
    config = os.environ.get("XDG_CONFIG_HOME", "")
    return (Path(config) if config.startswith("/") else Path.home() / ".config") / \
        "menus" / "applications-merged"


def directories_dir():
    """The menu folder files (`catalog::Dirs::directories`)."""
    data = os.environ.get("XDG_DATA_HOME", "")
    return (Path(data) if data.startswith("/") else Path.home() / ".local/share") / \
        "desktop-directories"


def lantern_state_dir():
    """lanternd's state dir (`companion::state_dir()`)."""
    state = os.environ.get("XDG_STATE_HOME", "")
    return (Path(state) if state.startswith("/") else Path.home() / ".local/state") / "lantern"


def devices_dir():
    """lanternd's device records (`companion::state_dir()/devices`)."""
    return lantern_state_dir() / "devices"


def windows_json():
    """The windows' remembered sizes (`window::sizes_path`)."""
    return lantern_state_dir() / "windows.json"


def size_key_of(pkg):
    """`Naming::size_key(pkg, 0, SERIAL)`: the bare package when menu.json's primary is SERIAL,
    else `<pkg>@<SERIAL>`."""
    try:
        primary = json.loads((lantern_state_dir() / "menu.json").read_text()).get("primary")
    except (OSError, ValueError, AttributeError):
        primary = None
    return pkg if primary == SERIAL else f"{pkg}@{SERIAL}"


def settings_file():
    """lanternd's settings file (`settings::default_path()`)."""
    config = os.environ.get("XDG_CONFIG_HOME", "")
    return (Path(config) if config.startswith("/") else Path.home() / ".config") / \
        "lantern" / "settings.toml"


def read_keys(path):
    """The [Desktop Entry] keys of the file at `path` (first value of each key)."""
    keys = {}
    for line in path.read_text(errors="replace").splitlines():
        if "=" in line and not line.startswith(("#", "[")):
            k, v = line.split("=", 1)
            keys.setdefault(k.strip(), v.strip())
    return keys


def tag(serial):
    """`naming::tag`: `[A-Za-z0-9_]` kept, any other character `_`, at most 64 chars."""
    return "".join(c if (c.isascii() and c.isalnum()) or c == "_" else "_" for c in serial[:64])


def entry_for(serial, pkg, user=0):
    """The (path, keys) of the `lantern.*.desktop` whose X-Lantern-Serial, X-Lantern-Package
    and X-Lantern-User are `serial` (None: SERIAL), `pkg` and `user`, or None."""
    serial = serial or SERIAL
    for path in sorted(applications_dir().glob("lantern.*.desktop")):
        try:
            keys = read_keys(path)
        except OSError:
            continue
        if (keys.get("X-Lantern-Serial") == serial and keys.get("X-Lantern-Package") == pkg
                and keys.get("X-Lantern-User") == str(user)):
            return path, keys
    return None


def app_id_of(pkg, serial=None):
    """The app_id of `pkg` (user 0) on `serial` (default SERIAL): its menu entry's stem, else
    `lantern.<pkg>`."""
    found = entry_for(serial or SERIAL, pkg)
    return found[0].stem if found else f"lantern.{pkg}"


def per_phone_entry(pkg, serial, name):
    """The text `catalog::desktop_file` writes for `pkg` (user 0) on non-primary phone `serial`
    (a bare `[A-Za-z0-9._:-]` serial): (file name, text)."""
    t = tag(serial)
    stem = f"lantern.{pkg}-p{t}"
    text = ("[Desktop Entry]\nType=Application\nVersion=1.5\n"
            f"Name={name}\nExec=\"{LANTERN}\" open --phone {serial} {pkg}\n"
            f"Categories=X-Lantern-{t};\nStartupWMClass={stem}\nStartupNotify=true\n"
            f"X-Lantern-Serial={serial}\nX-Lantern-Package={pkg}\nX-Lantern-User=0\n")
    return f"{stem}.desktop", text


def klipper(*args):
    """Klipper on the real session bus (never the nested one). A failure names only the method:
    the arguments may be the user's clipboard text, which is never logged."""
    try:
        r = subprocess.run(["qdbus6", "org.kde.klipper", "/klipper", *args], capture_output=True,
                           text=True, timeout=20, encoding="utf-8", errors="replace")
    except (OSError, subprocess.TimeoutExpired) as e:
        raise Fail(f"klipper {args[0]}: {type(e).__name__}")
    if r.returncode != 0:
        raise Fail(f"klipper {args[0]} -> {r.returncode}")
    return r.stdout


def reselect_lantern_ime(base_ime):
    """Item 37's cleanup: select the Lantern keyboard again so the session's own restore applies,
    but only while a session owns the keyboard (its journal or helpers are on the phone). With no
    session there is no restore left to undo it, so it is never selected; a Lantern keyboard
    found selected then (or after the session ended meanwhile) is replaced by `base_ime` and
    reported."""
    st = phone_state()
    if st["journal"] or st["helper_pids"]:
        adb("shell", "ime", "set", LANTERN_IME)
        st = phone_state()
        if st["journal"] or st["helper_pids"]:
            return
    if st["ime"] == LANTERN_IME:
        adb("shell", "ime", "set", base_ime)
        raise Fail(f"the Lantern keyboard was selected with no session; selected {base_ime}")


def cleanup(ok, *steps):
    """Runs every (what, fn) cleanup step even if an earlier one fails. If the item itself
    failed (`ok` false) the step errors are only noted, so they never mask its real failure;
    otherwise the first one is raised. Returns the step errors (empty when all ran)."""
    with cleanup_block():
        errors = []
        for what, fn in steps:
            try:
                fn()
            except Exception as e:
                errors.append(f"{what}: {type(e).__name__}: {e}")
                note(f"cleanup failed: {errors[-1]}")
        if ok and errors:
            raise Fail("cleanup: " + "; ".join(errors))
        return errors


def session_panel():
    """The panel state a session leaves: "Off" only with `screen_off = true` in settings.toml
    (read at each session start; the default leaves the phone's screen on)."""
    try:
        text = settings_file().read_text(errors="replace")
    except OSError:
        return "On"
    on = re.search(r"(?m)^\s*screen_off\s*=\s*true\s*(#.*)?$", text)
    return "Off" if on else "On"


def armed(st):
    """The phone as a ready session with no windows leaves it."""
    return (st["stay_on"] == STAY_ON_SESSION and st["panel"] == session_panel()
            and st["displays"] == ["0"]
            and len(st["forwards"]) == 1 and st["helper_pids"] and st["journal"])


# --- two phones (--pair) ------------------------------------------------------------------

def write_record_flags(serial, saved):
    """Puts `saved` ({key: value, or ABSENT}) back into `serial`'s device record under
    `devices/.lock` (lanternd's own record lock), through an fsynced temp file and a rename; a
    key saved as ABSENT is deleted. A record that is absent and had only ABSENT keys stays
    absent (no `{}` file is created)."""
    path = record_path(serial)
    if not path.exists() and all(v is ABSENT for v in saved.values()):
        note(f"{path.name}: absent before and after, nothing to put back")
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path.parent / ".lock", "a") as lock:
        fcntl.flock(lock.fileno(), fcntl.LOCK_EX)
        if not path.exists() and all(v is ABSENT for v in saved.values()):
            note(f"{path.name}: absent before and after, nothing to put back")
            return
        try:
            rec = json.loads(path.read_text())
        except (OSError, ValueError):
            rec = {}
        for k, v in saved.items():
            if v is ABSENT:
                rec.pop(k, None)
            else:
                rec[k] = v
        tmp = path.parent / f".{path.name}.tmp-suite-{os.getpid()}"
        try:
            with open(tmp, "w") as f:
                f.write(json.dumps(rec))
                f.flush()
                os.fsync(f.fileno())
            os.replace(tmp, path)
        finally:
            with cleanup_block():
                tmp.unlink(missing_ok=True)
    note(f"{path.name}: put back {', '.join(f'{k}={v!r}' for k, v in saved.items())}")


ABSENT = object()  # a record key that was not there


def pair_cleanup_steps(restore_clipboard, restore_settings, stop_daemon, wait_released,
                       restore_records, restore_env, wait_back):
    """`two_phones`' cleanup, in order, as (what, fn) for `cleanup()`."""
    return [("restore the PC clipboard", restore_clipboard),
            ("restore settings.toml", restore_settings),
            ("stop lanternd", stop_daemon),
            ("both phones released and restored", wait_released),
            ("put back both device records' off/live", restore_records),
            ("restore lanternd's environment (restarts it)", restore_env),
            (f"lanternd serving {SERIAL} again", wait_back)]


class two_phones:
    """Both SERIAL and OTHER connected at once (LANTERN_SERIAL lifted, `autoconnect = false`),
    for a PAIR item. Refuses before changing anything unless exactly those two phones are
    attached. Everything it changes is put back on exit (each step guarded, see
    `pair_cleanup_steps`), and lanternd is left serving SERIAL."""

    def __init__(self):
        check(OTHER, "two_phones: no OTHER phone (run with --pair or set LANTERN_OTHER_SERIAL)")
        self.phones = [SERIAL, OTHER]
        self.clipboard = None
        self.settings = None  # (saved?, bytes or None)
        self.records = {}
        self.env = None
        self.entered = False

    def __enter__(self):
        found = {s for s, state in attached(sh("adb", "devices", timeout=10)).items()
                 if state == "device"}
        check(found == {SERIAL, OTHER},
              f"two_phones needs exactly {SERIAL} and {OTHER} attached, found "
              f"{', '.join(sorted(found)) or 'none'}")
        try:
            # 1. The PC clipboard text.
            saved = klipper("getClipboardContents")
            self.clipboard = saved[:-1] if saved.endswith("\n") else saved
            note(f"saved the PC clipboard text ({len(self.clipboard)} chars)")
            # 2. settings.toml, then autoconnect off.
            path = settings_file()
            self.settings = (True, path.read_bytes() if path.exists() else None)
            edit_settings(self.settings[1], "autoconnect", "false")
            # 3. Both records' off/live.
            for s in self.phones:
                rec = device_record(s)
                self.records[s] = {k: rec.get(k, ABSENT) for k in ("off", "live")}
            # 4. Both baselines: OTHER first, while lanternd (LANTERN_SERIAL=SERIAL) leaves it
            # alone; SERIAL's stops lanternd if it serves SERIAL.
            for s in (OTHER, SERIAL):
                baseline(s)
            # 5. Every phone served.
            self.env = manager_env(unset=["LANTERN_SERIAL"])
            self.env.__enter__()
            self.entered = True
            # 6. Both connected.
            wait_daemon(15)
            for s in self.phones:
                note(f"lantern connect {s}: {lantern_cmd('connect', s)}")
            # 7. Both ready.
            _, secs = wait_until("both phones ready", 60, lambda: all(
                phone_status(s).get("state") == "ready" for s in self.phones), interval=0.5)
            note(f"both phones ready after {secs:.1f} s")
            # 8. A PIN-locked phone is unlocked by Sahaj (lanternd shows its Unlock notice).
            for s in self.phones:
                if device_locked(s) is True:
                    name = device_name(s)
                    check(MANUAL_RUN, f"{name} ({s}) is locked: unlock it, or run with --manual "
                                      "so the suite asks for it")
                    ask(f"Unlock {name}: click Unlock on its notification and type its PIN")
                    _, secs = wait_until(f"{name} unlocked (deviceLocked=0)", MANUAL_WAIT,
                                         lambda s=s: device_locked(s) is False, interval=0.5)
                    note(f"{name} unlocked after {secs:.1f} s")
        except BaseException:
            with cleanup_block():
                # A `with` never calls __exit__ when __enter__ raises: put everything back here.
                self.__exit__(*sys.exc_info())
                raise
        return self

    def __exit__(self, *exc):
        with cleanup_block():
            def restore_clipboard():
                if self.clipboard is not None:
                    klipper("setClipboardContents", self.clipboard)
                    note("restored the PC clipboard text")

            def restore_settings():
                if self.settings is None:
                    return
                path, saved = settings_file(), self.settings[1]
                if saved is None:
                    path.unlink(missing_ok=True)
                    note(f"removed {path} (it was absent)")
                else:
                    path.write_bytes(saved)
                    note(f"restored {path}")

            def wait_released():
                for s in self.phones:
                    if s in BASELINES:
                        st, secs = wait_phone(f"{s} released and restored", 20,
                                              lambda p, s=s: restored(p, s), s)
                    else:
                        st, secs = wait_phone(f"{s} released", 20, released, s)
                    note(f"{s} released after {secs:.1f} s (panel {st['panel']}, "
                         f"{st['wakefulness']})" + asleep_note(st))

            def restore_records():
                for s, saved in self.records.items():
                    write_record_flags(s, saved)

            def restore_env():
                if self.entered:
                    self.env.__exit__(*exc)
                else:
                    # The environment was never changed (or manager_env put it back itself), but
                    # lanternd was stopped above: start it so it serves SERIAL as before.
                    systemctl("start", UNIT)

            def wait_back():
                wait_daemon(15)
                wait_ready(20)
            cleanup(exc[0] is None, *pair_cleanup_steps(
                restore_clipboard, restore_settings, lambda: systemctl("stop", UNIT),
                wait_released, restore_records, restore_env, wait_back))
            return False


# --- KWin scripting ------------------------------------------------------------------------

# The nested compositor's private bus: no <servicedir>, no <standard_session_servicedirs/>, no
# <include>, so it can activate nothing (a `--session` bus activated xdg-desktop-portal-kde,
# which aborted and put a crash dialog on the real desktop). RUNTIME is the scratch runtime dir.
BUS_CONFIG = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <keep_umask/>
  <listen>unix:dir=RUNTIME</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"""


class Nested:
    """A private headless KWin (`--virtual`) on its own D-Bus, for a locked desktop."""

    def __init__(self):
        self.log = LOG_DIR / "nested-kwin.log"
        self.bus_pid = self.kwin = self.f = None
        # Scratch XDG config/data/state/cache dirs for the bus and KWin, so nothing they write
        # (kwinoutputconfig.json's Virtual-0 output, kwinrc, caches) lands in the user's real
        # ones, and a scratch XDG_RUNTIME_DIR (0700), so nothing the bus or KWin starts binds or
        # replaces a real session socket under /run/user (the bus itself activates nothing: see
        # BUS_CONFIG). No DISPLAY either: the nested KWin runs without Xwayland
        # and nothing it starts may reach the real X server.
        self.home = Path(tempfile.mkdtemp(prefix="lantern-nested-kwin-"))
        self.runtime = self.home / "runtime"
        self.runtime.mkdir(mode=0o700)
        os.chmod(self.runtime, 0o700)  # mkdir's mode is masked by the umask
        self.socket = f"lantern-test-{os.getpid()}"
        # Absolute, for the `lantern open` windows: they keep the real XDG_RUNTIME_DIR (lanternd's
        # socket is there) and reach the nested compositor by path.
        self.socket_path = str(self.runtime / self.socket)
        self.env = dict(os.environ)
        for var in ("WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "XAUTHORITY",
                    "DBUS_SESSION_BUS_ADDRESS"):
            self.env.pop(var, None)
        self.env["XDG_RUNTIME_DIR"] = str(self.runtime)
        for var in ("XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"):
            d = self.home / var.lower()
            d.mkdir()
            self.env[var] = str(d)
        self.bus_config = self.home / "bus.conf"
        self.bus_config.write_text(BUS_CONFIG.replace("RUNTIME", str(self.runtime)))
        try:
            out = sh("dbus-daemon", f"--config-file={self.bus_config}", "--fork",
                     "--print-address=1", "--print-pid=1", env=self.env)
            addr, pid = out.split()[:2]
            self.bus_pid = int(pid)
            self.env["DBUS_SESSION_BUS_ADDRESS"] = addr
            self.f = open(self.log, "w")
            # No --xwayland: the nested KWin starts no X server.
            self.kwin = subprocess.Popen(
                ["kwin_wayland", "--virtual", "--no-lockscreen", "--socket", self.socket,
                 "--width", "1920", "--height", "1080"],
                stdout=self.f, stderr=self.f, env=self.env, start_new_session=True)
            sock = Path(self.socket_path)
            wait_until("nested KWin up", 10, lambda: sock.exists() and sh(
                "qdbus6", "org.kde.KWin", "/Scripting", check_rc=False, env=self.env),
                interval=0.2)
        except BaseException:
            with cleanup_block():
                self.stop()  # a half-started bus or KWin never outlives a failed start
                raise

    def output(self):
        return self.log.read_text(errors="replace")

    def stop(self):
        if self.kwin and self.kwin.poll() is None:
            self.kwin.terminate()
            try:
                self.kwin.wait(5)
            except subprocess.TimeoutExpired:
                self.kwin.kill()
                self.kwin.wait(5)
        if self.f:
            self.f.close()
        # Services the private bus activated (xdg-desktop-portal-kde, ksecretd, ...) outlive it,
        # and could recreate files in the scratch dirs. They inherited its environment, so the
        # unique scratch path identifies exactly them.
        self._reap()
        if self.bus_pid and self._ours(self.bus_pid):
            try:
                os.kill(self.bus_pid, 15)
            except OSError:
                pass
        self._reap()
        shutil.rmtree(self.home, ignore_errors=True)

    def _ours(self, pid):
        """True if `pid` is ours and its environment carries the scratch path (so the private
        bus or KWin started it). Read fresh: a pid can exit and be reused at any time."""
        if pid == os.getpid():
            return False
        d = PROC / str(pid)
        try:
            return (d.stat().st_uid == os.getuid()
                    and str(self.home).encode() in (d / "environ").read_bytes())
        except OSError:
            return False

    def _started_here(self):
        return [int(d.name) for d in PROC.iterdir()
                if d.name.isdigit() and self._ours(int(d.name))]

    def _reap(self):
        pids = self._started_here()
        for sig in (15, 9):
            for pid in pids:
                if not self._ours(pid):  # re-validated right before each kill (pid reuse)
                    continue
                try:
                    os.kill(pid, sig)
                except OSError:
                    pass
            t0 = time.monotonic()
            while (pids := self._started_here()) and time.monotonic() - t0 < 3:
                time.sleep(0.1)
            if not pids:
                return
        note(f"nested session processes still running: {pids}")

    def extra_processes(self):
        """The pids carrying the scratch path in their environment other than the bus, KWin and
        KWin's descendants (followed by parent pid): what the private bus started."""
        def parent(pid):
            try:  # the field after the parenthesised command name: state, then the parent pid
                return int((PROC / str(pid) / "stat").read_text()
                           .rsplit(")", 1)[1].split()[1])
            except (OSError, ValueError, IndexError):
                return None

        def from_kwin(pid):
            seen = set()
            while pid and pid not in seen:
                if self.kwin and pid == self.kwin.pid:
                    return True
                seen.add(pid)
                pid = parent(pid)
            return False
        return [pid for pid in self._started_here()
                if pid != self.bus_pid and not from_kwin(pid)]


NESTED_CHECK_WAIT = 3  # seconds after the script for anything the bus started to show up


def nested_check():
    """--nested-check: starts Nested, runs the ACTIVE script on it, waits NESTED_CHECK_WAIT s and
    checks that nothing but the bus and KWin runs with the scratch path. Needs no phone and
    never reads lanternd; stops Nested on every path. Returns the exit code."""
    global NESTED
    try:
        NESTED = Nested()  # a failed start stops what it started
        lines = kwin(ACTIVE, "lantern_nested_check")
        if not lines or not lines[0].startswith("active="):
            raise Fail(f"the ACTIVE script did not answer ({lines})")
        time.sleep(NESTED_CHECK_WAIT)
        extra = NESTED.extra_processes()
        if extra:
            raise Fail(f"the private bus started processes {extra}")
    except KeyboardInterrupt as e:  # SIGTERM/SIGHUP (install_signal_handlers) or Ctrl-C
        print(f"nested-check: FAIL interrupted ({e})", flush=True)
        return 1
    except Exception as e:
        print(f"nested-check: FAIL {e}", flush=True)
        return 1
    finally:
        # final: a signal during the stop is held until it ends, then dropped (the check keeps
        # its own result); enter_cleanup already ignores any further one.
        with cleanup_block(final=True):
            nested, NESTED = NESTED, None
            if nested:
                nested.stop()
    print("nested-check: PASS (bus started nothing)", flush=True)
    return 0


def kwin(js, name):
    """Runs a KWin script; returns the lines it print()ed (tagged), read back from the journal
    (or from the nested KWin's log)."""
    tag = f"LANTERN-T-{os.getpid()}-{time.monotonic_ns()}"
    path = LOG_DIR / f"{name}.js"
    path.write_text(js.replace("TAG", json.dumps(tag)))
    since = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
    env = NESTED.env if NESTED else None

    def printed():
        text = NESTED.output() if NESTED else sh(
            "journalctl", "--user", "--since", since, "--no-pager", "-o", "cat")
        return [l.split(tag, 1)[1].strip() for l in text.splitlines() if tag in l]
    sh("qdbus6", "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting.unloadScript", name,
       check_rc=False, env=env)
    sid = sh("qdbus6", "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting.loadScript",
             path, name, env=env).strip()
    sh("qdbus6", "org.kde.KWin", f"/Scripting/Script{sid}", "org.kde.kwin.Script.run", env=env)
    try:
        out, _ = wait_until(f"kwin script {name} output", 3, printed)
    finally:
        with cleanup_block():
            sh("qdbus6", "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting.unloadScript", name,
               check_rc=False, env=env)
    return out


FIND = """
const wins = (workspace.windowList ? workspace.windowList() : workspace.clientList())
    .filter(w => String(w.resourceClass) === CLASS);
print(TAG + " count=" + wins.length);
"""

DESCRIBE = FIND + """
for (const w of wins) {
    const c = w.clientGeometry, f = w.frameGeometry;
    print(TAG + " resourceClass=" + w.resourceClass + " desktopFileName=" + w.desktopFileName
          + " caption=" + w.caption + " client=" + c.width + "x" + c.height
          + " frame=" + f.width + "x" + f.height
          + " output=" + (w.output ? w.output.name : "?")
          + " scale=" + (w.output ? w.output.devicePixelRatio : "?"));
}
"""

RESIZE = FIND + """
for (const w of wins) {
    const c = w.clientGeometry, f = w.frameGeometry;
    const dw = f.width - c.width, dh = f.height - c.height;
    w.frameGeometry = {x: f.x, y: f.y, width: WIDTH + dw, height: HEIGHT + dh};
    print(TAG + " resized client " + c.width + "x" + c.height + " -> " + w.clientGeometry.width
          + "x" + w.clientGeometry.height + " scale=" + (w.output ? w.output.devicePixelRatio : "?"));
}
"""

CLOSE = FIND + """
for (const w of wins) { w.closeWindow(); print(TAG + " closed " + w.resourceClass); }
"""

MINIMIZE = FIND + """
for (const w of wins) { w.minimized = true; print(TAG + " minimized " + w.resourceClass); }
"""

ACTIVE = """
const w = workspace.activeWindow || workspace.activeClient;
print(TAG + " active=" + (w ? w.resourceClass : ""));
"""

# Item 50 (automatic): makes "his" window KWin's active one by script. Unlike his click this is
# no input: KWin's last input (its last interaction serial) stays with the window he used
# before, and that app can still get an xdg-activation token with its own last input serial and
# activate itself (KWin 6.6 `requestToken`/`mayActivate`; fix 7 round 1, scratch spike 3 of 3).
# --manual runs item 50 by hand instead (UNFOCUS, then his click).
ACTIVATE = FIND + """
for (const w of wins) { workspace.activeWindow = w; print(TAG + " activated"); }
"""

# Item 50 by hand (--manual): leaves KWin with no active window (activateWindow(null) resets the
# focus), so only his own click (or key) can make his window the active one again, and his window
# then holds KWin's last input.
UNFOCUS = """
workspace.activeWindow = null;
const w = workspace.activeWindow || workspace.activeClient;
print(TAG + " active=" + (w ? w.resourceClass : ""));
"""


def his_click_activates(his_class):
    """Item 50 by hand (--manual): resets KWin's focus to no window (UNFOCUS), asks Sahaj to click
    his new Settings window's title bar and waits (MANUAL_WAIT) until his window is KWin's active
    one. Fails at once if his window is still active after the reset (his click would make no
    observable change). Another window activated meanwhile doesn't matter: only his input makes
    his window active (Lantern's window asks for no activation)."""
    lines = kwin(UNFOCUS, "lantern_unfocus")
    check(lines and lines[0] != f"active={his_class}",
          "his window is still KWin's active one after the focus reset (no window should be)")
    ask(f"Click the title bar of your new Settings window ({SERIAL}) once now, not its content "
        f"(a click there taps the phone); then leave the keyboard and mouse alone until item 50 "
        f"ends.")
    _, secs = wait_until("his click: his window KWin's active one", MANUAL_WAIT,
                         lambda: active_class() == his_class, interval=0.3)
    note(f"his window is KWin's active one by his click after {secs:.1f} s (it holds KWin's "
         f"last input)")


def kwin_on(pkg, js, name, serial=None, **subst):
    """Runs `js` on the windows of `pkg` on `serial` (default SERIAL): CLASS is its app_id
    (`app_id_of`), which a window without --phone has only if it resolved SERIAL and named
    itself after its entry."""
    js = js.replace("CLASS", json.dumps(app_id_of(pkg, serial)))
    for k, v in subst.items():
        js = js.replace(k, str(v))
    return kwin(js, name)


# --- Window audio (items 55-60) ------------------------------------------------------------
# A throwaway test app (built by `tools/build.py testaudio`, never shipped) plays and records
# tones; lanternd plays and records through a test sink and source the suite loads into the
# PC's PipeWire (LANTERN_DEBUG_AUDIO_SINK/SOURCE): no item plays to his real output or records
# his real microphone. Samples stay in memory: never printed, logged or written to a file.

ROOT = Path(__file__).resolve().parent.parent
TEST_APP = "dev.lantern.test.audio"
TEST_APP_B = "dev.lantern.test.audio.b"
TEST_APPS = (TEST_APP, TEST_APP_B)
TEST_APKS = {TEST_APP: ROOT / "build/testaudio/lantern-test-audio.apk",
             TEST_APP_B: ROOT / "build/testaudio/lantern-test-audio-b.apk"}
TONE_SERVICE = "dev.lantern.test.audio.ToneService"  # fully qualified in both packages
TONE_TAG = "LanternTestAudio"  # the test app's logcat tag
RECORD_AUDIO = "android.permission.RECORD_AUDIO"
AUDIO_CAP_FILE = "/data/local/tmp/lantern-test-audio-cap"  # the helper's cap seam (Decision 11)
TEST_SINK = "lantern-test-sink"
TEST_SOURCE = "lantern-test-source"
SINK_SEAM, SOURCE_SEAM = "LANTERN_DEBUG_AUDIO_SINK", "LANTERN_DEBUG_AUDIO_SOURCE"
AUDIO_DIR = "lantern-test-audio"  # under /run/user/<uid>: the two FIFOs, 0700
# The phone's settings table: read before, during and after; equal (Lantern writes none).
AUDIO_KEYS = (("global", "mode_ringer"), ("system", "volume_music_speaker"),
              ("system", "volume_voice_earpiece"))
REMOTE_SUBMIX = 25  # AudioDeviceInfo.TYPE_REMOTE_SUBMIX: a stream under a Lantern rule
AUDIO_RATE = 48000
FRAME_BYTES = 4  # s16le stereo
FEED_HZ, FEED_AMP = 440, 8000  # what the test source feeds lanternd's capture
SINK_KEEP = 4  # s of the test sink the reader keeps (memory only)
PACTL, PW_LINK, PGREP = "pactl", "pw-link", "pgrep"
HELPER_PGREP = "pgrep -f '^app_process / dev[.]lantern[.]helper[.]Main'"
# lanternd's status texts (audio::MIC_SETTING_OFF, ipc_audio::{SOUND_OFF_MSG, AGENT_AUDIO_MSG})
# and the helper's (WindowAudio.MSG_LIMIT).
MIC_SETTING_OFF = "PC microphone turned off in Lantern settings"
SOUND_OFF_MSG = "off in Lantern settings"
AGENT_AUDIO_MSG = "opened by an agent"
LIMIT_MSG = "the phone's limit of audio rules is reached"
AUDIO_ON_WAIT = 5  # s: a new window's sound and mic read `on`
MIX_WAIT = 5  # s: the phone lists a window's two rules
CHILD_WAIT = 3  # s: a capture starts or ends, a window's children end
SETTINGS_POLL = 2.0  # s: lanternd's settings-file poll (settings.rs)
# m2, item 57: after a settings.toml edit, two polls (the poll's own delay can run late) and then
# the capture's end: about 7 s
MIC_OFF_WAIT = 2 * SETTINGS_POLL + CHILD_WAIT
KILL_MIX_WAIT = 2  # s: the rules are gone after the helper's kill -9
OPEN_WAIT = 20  # s: `lantern open` logs `opened`
TONE_GRACE = 10  # s beyond a tone's length for its `done` line
READY_WAIT = 45  # s: lanternd serves SERIAL again (after the rig's restart, after item 59's kill)
ROUTE_WAIT = 5  # s: a window's PC player or capture appears linked to the test sink or source
ROUTE_SECS = 30  # s: the near-silent run that shows the sound's route; the real tone replaces it
MIC_REC_SECS = 8  # s: item 56's recording; the PC capture starts ~2-3 s after it (Moto)
ROUTE_AMP = 1  # peak of 32767 (about -90 dBFS): the helper sends no all-zero block, so not 0


def tone_share(raw, hz, rate=AUDIO_RATE):
    """The share of a `hz` tone in s16le stereo `raw` (Goertzel power over total energy on the
    mono mix, as the test app's ToneMath.share): 1.0 for a pure tone, 0.0 for silence or no
    samples."""
    import array
    import math
    n = len(raw) // FRAME_BYTES
    if n == 0:
        return 0.0
    a = array.array("h")
    a.frombytes(bytes(raw[:n * FRAME_BYTES]))
    if sys.byteorder == "big":
        a.byteswap()
    c = 2 * math.cos(2 * math.pi * hz / rate)
    s1 = s2 = energy = 0.0
    for k in range(n):
        x = (a[2 * k] + a[2 * k + 1]) / 2
        s0 = x + c * s1 - s2
        s2, s1 = s1, s0
        energy += x * x
    power = s1 * s1 + s2 * s2 - c * s1 * s2
    return 2 * power / (n * energy) if energy > 0 else 0.0


def pactl(*args, timeout=10):
    """`pactl <args>` (only the rig's and the backstops' own commands): its stdout. A missing,
    failing or hung pactl is a Fail naming the subcommand only."""
    try:
        r = subprocess.run([PACTL, *map(str, args)], capture_output=True, text=True,
                           timeout=timeout)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise Fail(f"pactl {args[0] if args else ''}: {type(e).__name__}")
    if r.returncode != 0:
        raise Fail(f"pactl {args[0] if args else ''} -> {r.returncode}")
    return r.stdout


def pactl_answers():
    """True if PipeWire's pulse server answers `pactl info`."""
    try:
        pactl("info")
        return True
    except Fail:
        return False


def module_id(out):
    """The id `pactl load-module` printed (a lone number); anything else is a Fail, never a
    guess."""
    m = re.fullmatch(r"\s*(\d+)\s*", out or "")
    if not m:
        raise Fail("pactl load-module printed no module id")
    return int(m.group(1))


TEST_NODE = re.compile(r"(?<![\w-])lantern-test-(sink|source)(?![\w-])")


def test_module_ids(listing):
    """The ids in `pactl list short modules` whose arguments name the test sink or source."""
    ids = []
    for line in listing.splitlines():
        parts = line.split("\t")
        if len(parts) >= 3 and parts[0].strip().isdigit() and TEST_NODE.search(parts[2]):
            ids.append(int(parts[0]))
    return ids


def parse_mixes(text):
    """The phone's audio mixes in `dumpsys audio` (the sum of `^<n> AudioMix, reg:`); None when
    the text is not an audio dump (no `Actual mode =` line), never 0 for an unread phone."""
    if not re.search(r"(?m)Actual mode = \w+", text or ""):
        return None
    return sum(int(n) for n in re.findall(r"(?m)^(\d+) AudioMix, reg:", text))


def audio_mixes(serial=None):
    """The phone's audio mix count (`parse_mixes`), None when adb or dumpsys fails."""
    try:
        return parse_mixes(adb("shell", "dumpsys", "audio", timeout=30, serial=serial))
    except Fail:
        return None


def audio_mode(serial=None):
    """`dumpsys audio`'s `Actual mode` (MODE_NORMAL outside a call), None when unread."""
    try:
        text = adb("shell", "dumpsys", "audio", timeout=30, serial=serial)
    except Fail:
        return None
    m = re.search(r"Actual mode = (\w+)", text)
    return m.group(1) if m else None


def audio_keys(serial=None):
    """AUDIO_KEYS plus `Actual mode`, read only: {"<ns> <key>": value, "Actual mode": mode}."""
    keys = {f"{ns} {k}": adb("shell", "settings", "get", ns, k, serial=serial).strip()
            for ns, k in AUDIO_KEYS}
    mode = audio_mode(serial)
    check(mode is not None, "the phone's audio mode is unreadable (dumpsys audio)")
    keys["Actual mode"] = mode
    return keys


def keys_changed(before, now):
    """The AUDIO_KEYS (and mode) whose value differs, as `name: before -> now`."""
    return [f"{k}: {before.get(k)} -> {now.get(k)}" for k in sorted(set(before) | set(now))
            if before.get(k) != now.get(k)]


def pw_cat_children():
    """lanternd's `pw-cat` children (`pgrep -P <MainPID> -a pw-cat`), one command line each; []
    when it has none. A read that can't tell (lanternd not running, pgrep failing) is a Fail,
    never "none"."""
    pid = lanternd_pid()
    check(pid.isdigit() and pid != "0", "lanternd is not running")
    try:
        r = subprocess.run([PGREP, "-P", pid, "-a", "pw-cat"], capture_output=True, text=True,
                           timeout=10)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise Fail(f"cannot tell lanternd's pw-cat children ({type(e).__name__})")
    lines = [l for l in r.stdout.splitlines() if l.strip()]
    if r.returncode == 0 and lines and all(l.split()[0].isdigit() for l in lines):
        return lines
    if r.returncode == 1 and not lines:
        return []
    raise Fail(f"cannot tell lanternd's pw-cat children (pgrep exit {r.returncode})")


def children_of(children, kind, win=None):
    """The `pw-cat --<kind>` command lines in `children` (kind `playback` or `record`); with
    `win`, only those naming that window's node (`lantern-sound-<win>`/`lantern-mic-<win>`)."""
    node = None if win is None else (f"lantern-sound-{win}" if kind == "playback"
                                     else f"lantern-mic-{win}")
    return [c for c in children if f" --{kind} " in f" {c} "
            and (node is None or f'node.name="{node}"' in c)]


def pw_links():
    """`pw-link -l` (read only; kept in memory, never printed: it names his other programs)."""
    try:
        r = subprocess.run([PW_LINK, "-l"], capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise Fail(f"pw-link -l: {type(e).__name__}")
    if r.returncode != 0:
        raise Fail(f"pw-link -l -> {r.returncode}")
    return r.stdout


def node_links(text, node):
    """(port, "<-" or "->", peer) for each link of node `node`'s ports in `pw-link -l` output
    `text` (kept in memory, never printed)."""
    prefix = node + ":"
    port, links = None, []
    for line in text.splitlines():
        if not line.strip():
            continue
        if not line[0].isspace():
            port = line.strip()
            continue
        m = re.match(r"\s*\|(<-|->)\s*(\S.*)$", line)
        if m and port and port.startswith(prefix):
            links.append((port, m.group(1), m.group(2).strip()))
    return links


def route_problems(links, way, test_node):
    """What is wrong with `links` (node_links) for a node whose `way` links ("->" for a player,
    "<-" for a capture) must reach only `test_node`'s ports: a port whose name contains
    `monitor`, or a peer that is not the test node's. Names only the window's own ports."""
    problems = []
    for port, w, peer in links:
        if "monitor" in port.lower() or "monitor" in peer.lower():
            problems.append(f"{port} is linked with a port whose name contains 'monitor'")
        elif w == way and not peer.startswith(test_node + ":"):
            problems.append(f"{port} is linked to a non-test device (not {test_node}'s ports)")
    return problems


def mic_link_problems(text, win):
    """What is wrong with window `win`'s capture node in `pw-link -l` output `text` ([] when
    nothing): its inputs must be linked, only from the test source's ports, and no port linked
    with it may name a monitor. The problems name only the window's own ports."""
    node = f"lantern-mic-{win}"
    links = node_links(text, node)
    problems = []
    if not [l for l in links if l[1] == "<-"]:
        problems.append(f"{node}'s inputs are linked from nothing")
    return problems + route_problems(links, "<-", TEST_SOURCE)


def targets(child, node):
    """True if the pw-cat command line `child` names `--target <node>`."""
    return f" --target {node} " in f" {child} "


def lanternd_seams():
    """The audio seams in lanternd's own environment (`/proc/<MainPID>/environ`): {name: value}
    of those set, None when lanternd is not running. "Not running" needs two facts (N3): the
    unit's MainPID is 0 or absent (or its process is gone), and no `lantern daemon` process of
    this user is in /proc (`lanternd_pids`). A read that can't tell, or facts that disagree, is a
    Fail."""
    pid = lanternd_pid()
    if not pid.isdigit() or pid == "0":
        return not_running()
    try:
        raw = (PROC / pid / "environ").read_bytes()
    except FileNotFoundError:
        return not_running()  # it exited meanwhile
    except OSError as e:
        raise Fail(f"cannot read lanternd's environment ({type(e).__name__})")
    out = {}
    for kv in raw.split(b"\0"):
        k, _, v = kv.partition(b"=")
        name = k.decode(errors="replace")
        if name in (SINK_SEAM, SOURCE_SEAM):
            out[name] = v.decode(errors="replace")
    return out


def not_running():
    """None when no `lantern daemon` of this user is in /proc; a Fail when one is (the unit says
    lanternd is not running, /proc disagrees) or /proc can't be read."""
    try:
        pids = lanternd_pids()
    except OSError as e:
        raise Fail(f"cannot list lanternd's processes ({type(e).__name__})")
    if pids:
        raise Fail(f"lanternd's unit has no MainPID but {len(pids)} `lantern daemon` process(es) "
                   "run: cannot tell its environment")
    return None


def lanternd_off_seams():
    """M2: True only when lanternd is confirmed not running or running without either audio
    seam (an unload of the test nodes then moves nothing to his real devices)."""
    try:
        seams = lanternd_seams()
    except Fail:
        return False
    return not seams


def require_seams(item):
    """G1: lanternd runs with both seams naming the test nodes, read from its own environment;
    else the item refuses (nothing played or recorded yet)."""
    try:
        seams = lanternd_seams()
    except Fail as e:
        raise Refused(f"item {item}: {e}; nothing played or recorded")
    if seams != {SINK_SEAM: TEST_SINK, SOURCE_SEAM: TEST_SOURCE}:
        raise Refused(f"item {item}: lanternd does not run with {SINK_SEAM}={TEST_SINK} and "
                      f"{SOURCE_SEAM}={TEST_SOURCE}; nothing played or recorded")


def sound_routed(win):
    """True once window `win`'s PC player runs with `--target` the test sink and `pw-link -l`
    shows its outputs linked, only to the test sink's ports; False while not yet. A player
    started otherwise or linked elsewhere ends the item at once (Abort)."""
    plays = children_of(pw_cat_children(), "playback", win)
    if not plays:
        return False
    abort_if(len(plays) != 1 or not targets(plays[0], TEST_SINK),
             f"window {win}'s PC player is not started with --target {TEST_SINK}: it may be "
             "linked to a non-test device")
    links = node_links(pw_links(), f"lantern-sound-{win}")
    problems = route_problems(links, "->", TEST_SINK)
    abort_if(problems, "the window's PC sound: " + "; ".join(problems))
    return bool([l for l in links if l[1] == "->"])


def mic_routed(win):
    """True once window `win`'s PC microphone capture runs with `--target` the test source and
    `pw-link -l` shows its inputs linked, only from the test source's ports; False while not
    yet. A capture started otherwise or linked elsewhere ends the item at once (Abort)."""
    recs = children_of(pw_cat_children(), "record", win)
    if not recs:
        return False
    abort_if(len(recs) != 1 or not targets(recs[0], TEST_SOURCE),
             f"window {win}'s PC microphone capture is not started with --target {TEST_SOURCE}: "
             "it may be linked to a non-test device")
    links = node_links(pw_links(), f"lantern-mic-{win}")
    problems = route_problems(links, "<-", TEST_SOURCE)
    abort_if(problems, "the window's PC microphone: " + "; ".join(problems))
    return bool([l for l in links if l[1] == "<-"])


def prove_sound_route(item, win, tag):
    """G1, before any audible tone: the test app plays at amplitude ROUTE_AMP (1 of 32767, about
    -90 dBFS: inaudible wherever it goes; 0 would never reach the PC, the helper drops all-zero blocks)
    until window `win`'s PC player shows its route (`sound_routed`) within ROUTE_WAIT; a route
    to anything else fails the item at once, a route that can't be shown in time refuses it.
    The silent run keeps going: the real tone's start ends it (ToneRuns) and the player stays."""
    start_tone(TEST_APP, tag, play_hz=1000, amp=ROUTE_AMP, secs=ROUTE_SECS, usage=2)
    try:
        wait_until(f"window {win}'s PC sound linked only to {TEST_SINK}", ROUTE_WAIT,
                   lambda: sound_routed(win), interval=0.2)
    except Abort:
        raise
    except Fail as e:
        raise Refused(f"item {item}: the route of window {win}'s sound to {TEST_SINK} could "
                      f"not be shown ({e}); nothing audible was played")
    note(f"lantern-sound-{win} is linked only to {TEST_SINK} (shown at amplitude {ROUTE_AMP})")


def helper_main_pids(serial=None):
    """The phone's helper (`app_process / dev.lantern.helper.Main …`) pids, by one quoted shell
    command; [] when none. A read that can't tell is a Fail."""
    args = ["adb", "-s", serial or SERIAL, "shell", HELPER_PGREP]
    try:
        r = subprocess.run(args, capture_output=True, text=True, timeout=20)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise Fail(f"cannot tell the helper's pid ({type(e).__name__})")
    words = r.stdout.split()
    if r.returncode == 0 and words and all(w.isdigit() for w in words):
        return [int(w) for w in words]
    if r.returncode == 1 and not words and not r.stderr.strip():
        return []
    raise Fail(f"cannot tell the helper's pid (adb shell pgrep exit {r.returncode})")


def grant_audio(pkg):
    """RECORD_AUDIO for a test app; never for anything else (the companion never gets it)."""
    check(pkg in TEST_APPS, f"RECORD_AUDIO is granted only to the test apps, not {pkg}")
    adb("shell", "pm", "grant", pkg, RECORD_AUDIO)


def test_app_installed(pkg, serial=None):
    out = adb("shell", "pm", "list", "packages", pkg, serial=serial)
    return f"package:{pkg}" in out.split()


def uninstall_test_app(pkg, serial=None):
    """Uninstalls a test app (only those); True if it was installed."""
    check(pkg in TEST_APPS, f"only the test apps are uninstalled, not {pkg}")
    if not test_app_installed(pkg, serial):
        return False
    adb("uninstall", pkg, timeout=60, serial=serial)
    return True


def start_tone(pkg, tag, play_hz=0, rec_src=-1, find_hz=440, secs=5, amp=1600, usage=2):
    """Starts the test app's ToneService (a shell-only foreground service) with these extras."""
    check(pkg in TEST_APPS, f"not a test app: {pkg}")
    extras = []
    for k, v in (("play_hz", play_hz), ("usage", usage), ("rec_src", rec_src),
                 ("find_hz", find_hz), ("secs", secs), ("amp", amp)):
        extras += ["--ei", k, str(int(v))]
    adb("shell", "am", "start-foreground-service", "-n", f"{pkg}/{TONE_SERVICE}", *extras,
        "--es", "tag", tag)


def stop_tone(pkg):
    """Ends whatever the test app plays or records (`am force-stop`, the test app only)."""
    check(pkg in TEST_APPS, f"not a test app: {pkg}")
    adb("shell", "am", "force-stop", pkg)


def audio_tag(item):
    return f"lt{item}-{os.getpid()}"


def tone_events(since, tag):
    """The test app's log lines of run `tag` since phone time `since`, as dicts
    ({"event": "play", "sec": "0", "dev": "25", …})."""
    out = []
    for _, msg in logcat_since(since, [TONE_TAG]):
        fields = dict(kv.split("=", 1) for kv in msg.split() if "=" in kv)
        if fields.get("tag") == tag:
            out.append(fields)
    return out


def tone_error(events):
    errs = [e for e in events if e.get("event") == "error"]
    return errs and f"the test app logged an error (where={errs[0].get('where')} " \
                    f"class={errs[0].get('class')})"


def wait_tone(since, tag, what, timeout, pred):
    """Waits until `pred(events)` holds for run `tag`'s lines; an `error` line ends the wait."""
    def seen():
        ev = tone_events(since, tag)
        why = tone_error(ev)
        abort_if(why, why)
        return pred(ev) and ev
    ev, _ = wait_until(what, timeout, seen, interval=0.5)
    return ev


def played_secs(events):
    return max([int(e["sec"]) for e in events if e.get("event") == "play"
                and e.get("sec", "").isdigit()], default=-1)


def done(events):
    return any(e.get("event") == "done" for e in events)


def wait_tone_done(since, tag, secs):
    return wait_tone(since, tag, f"the test app's run {tag} ends", secs + TONE_GRACE, done)


def test_windows(st, pkg):
    return [w for w in st.get("windows", []) if w.get("pkg") == pkg
            and w.get("phone", SERIAL) == SERIAL]


def window_audio(win):
    """Window `win`'s `audio` in `lantern status` ({} when it has none)."""
    for w in status().get("windows", []):
        if w.get("id") == win:
            return w.get("audio") or {}
    raise Fail(f"window {win} is not in lantern status")


def halves(audio):
    s, m = audio.get("sound") or {}, audio.get("mic") or {}
    return (s.get("state"), s.get("msg")), (m.get("state"), m.get("msg"))


def wait_audio(win, sound, mic, timeout, msg=None):
    """Waits until window `win`'s status reads sound `sound` and mic `mic` (each half's msg ==
    `msg` when given); returns its audio. The failure names the last states read."""
    last = []

    def match():
        a = window_audio(win)
        (s, sm), (m, mm) = halves(a)
        last[:] = [s, sm, m, mm]
        return (s == sound and m == mic and (msg is None or sm == mm == msg)) and a
    try:
        a, _ = wait_until(f"window {win}'s audio {sound}/{mic}", timeout, match, interval=0.2)
    except Fail as e:
        raise Fail(f"{e}; last read: sound {last[:2]}, mic {last[2:]}" if last else str(e))
    return a


def wait_mixes(want, timeout, what):
    """Waits until the phone lists `want` audio mixes; the failure names the last count."""
    last = []

    def match():
        n = audio_mixes()
        last[:] = [n]
        return n == want
    try:
        wait_until(what, timeout, match, interval=0.2)
    except Fail:
        got = last[0] if last else None
        raise Fail(f"{what}: the phone lists {'an unreadable number of' if got is None else got} "
                   f"audio mixes, want {want}")


def mixes_now(item):
    n = audio_mixes()
    check(n is not None, f"item {item}: the phone's audio mixes are unreadable (dumpsys audio)")
    return n


def open_test_window(pkg, tag):
    """`lantern open --phone SERIAL <pkg>` (a test app): (the Window, its id from lantern
    status)."""
    check(pkg in TEST_APPS, f"not a test app: {pkg}")
    w = Window(pkg, tag, phone=SERIAL)
    wait_until(f"{pkg}'s window opened", OPEN_WAIT, lambda: w.find("opened"))
    ws, _ = wait_until(f"{pkg}'s window in lantern status", 5,
                       lambda: test_windows(status(), pkg), interval=0.2)
    check(len(ws) == 1, f"{len(ws)} windows of {pkg} in lantern status, want 1")
    note(f"opened {pkg}: window {ws[0]['id']}")
    return w, ws[0]["id"]


def close_test_window(w, win):
    """Ends the window's `lantern open` and waits until lanternd no longer lists it."""
    w.kill()
    wait_until(f"window {win} gone", 10,
               lambda: all(x.get("id") != win for x in status().get("windows", [])),
               interval=0.3)


def no_children(what, timeout):
    """Waits until lanternd has no pw-cat child; the failure counts what is left."""
    last = []

    def none_left():
        kids = pw_cat_children()
        last[:] = kids
        return not kids
    try:
        wait_until(what, timeout, none_left, interval=0.2)
    except Fail:
        raise Fail(f"{what}: lanternd still runs {len(last)} pw-cat child(ren) "
                   f"({len(children_of(last, 'playback'))} playback, "
                   f"{len(children_of(last, 'record'))} record)")


def audio_settings_off(path=None):
    """The window audio keys settings.toml sets false (app_sound, pc_microphone)."""
    path = path or settings_file()
    text = path.read_text(errors="replace") if path.exists() else ""
    return [k for k in ("app_sound", "pc_microphone")
            if re.search(rf"(?m)^\s*{k}\s*=\s*false\b", text)]


def write_settings(saved_file, values):
    """Writes settings.toml as `saved_file` (bytes or None) with each `key = value` of `values`
    instead of any line setting that key."""
    path = settings_file()
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(settings_bytes(saved_file, values))


def settings_bytes(saved_file, values):
    """The exact bytes write_settings writes for `saved_file` and `values`."""
    text = (saved_file or b"").decode(errors="replace")
    lines = [l for l in text.splitlines()
             if not any(re.match(rf"\s*{k}\s*=", l) for k in values)]
    return ("\n".join(lines + [f"{k} = {v}" for k, v in values.items()]) + "\n").encode()


def put_back_settings(path, saved_file):
    """settings.toml as it was (`saved_file` bytes, None: absent); untouched when it already is."""
    now = path.read_bytes() if path.exists() else None
    if now == saved_file:
        return
    if saved_file is None:
        path.unlink(missing_ok=True)
    else:
        path.write_bytes(saved_file)
    note(f"settings.toml as before ({'absent' if saved_file is None else 'restored'})")


def audio_guard(item):
    """Each audio item's start, inside its rig: lanternd settled after the rig's restart and
    serving SERIAL, both audio seams in lanternd's own environment (else REFUSED), no test app
    with a Lantern window, no pw-cat child of lanternd (so every
    later count of children is the item's own)."""
    settle()
    st, _ = wait_ready(READY_WAIT)
    require_seams(item)
    left = [w for pkg in TEST_APPS for w in test_windows(st, pkg)]
    check(not left, f"item {item}: a test app already has a Lantern window")
    kids = pw_cat_children()
    check(not kids, f"item {item}: lanternd already runs {len(kids)} pw-cat child(ren) (another "
                    "window's sound or microphone): close the Lantern windows and run again")


class SinkReader:
    """Reads the test sink's FIFO in its own thread and keeps the last SINK_KEEP s in memory
    (never written anywhere). `stop()` ends the thread."""

    def __init__(self, path):
        self.path = Path(path)
        self.halt = threading.Event()
        self.lock = threading.Lock()
        self.buf = bytearray()
        self.thread = None

    def start(self):
        self.thread = threading.Thread(target=self._run, name="lantern-test-sink", daemon=True)
        self.thread.start()

    def _run(self):
        import select
        keep = SINK_KEEP * AUDIO_RATE * FRAME_BYTES
        # Non-blocking: the open never waits for a writer, and `stop()` is seen within 0.2 s.
        with open(os.open(self.path, os.O_RDONLY | os.O_NONBLOCK), "rb", buffering=0) as f:
            while not self.halt.is_set():
                ready, _, _ = select.select([f], [], [], 0.2)
                if not ready:
                    continue
                try:
                    data = f.read(65536)
                except BlockingIOError:
                    continue
                if not data:  # no writer (yet): EOF
                    time.sleep(0.05)
                    continue
                with self.lock:
                    self.buf += data
                    extra = len(self.buf) - keep
                    if extra > 0:
                        del self.buf[:extra - extra % FRAME_BYTES]

    def clear(self):
        with self.lock:
            self.buf = bytearray()

    def last_second(self):
        """The last whole second read (s16le stereo bytes), None before a second has come."""
        size = AUDIO_RATE * FRAME_BYTES
        with self.lock:
            n = len(self.buf) - len(self.buf) % FRAME_BYTES
            return bytes(self.buf[n - size:n]) if n >= size else None

    def stop(self):
        self.halt.set()
        if self.thread is not None:
            self.thread.join(3)
            check(not self.thread.is_alive(), f"{self.path.name}'s thread did not stop")


class SourceFeeder:
    """Feeds the test source's FIFO in its own thread, in real time: a FEED_HZ tone at FEED_AMP
    (s16le stereo, 10 ms blocks). `stop()` ends the thread."""

    def __init__(self, path):
        self.path = Path(path)
        self.halt = threading.Event()
        self.thread = None

    def start(self):
        self.thread = threading.Thread(target=self._run, name="lantern-test-source",
                                       daemon=True)
        self.thread.start()

    @staticmethod
    def second():
        import array
        import math
        a = array.array("h")
        for k in range(AUDIO_RATE):
            s = int(round(math.sin(2 * math.pi * FEED_HZ * k / AUDIO_RATE) * FEED_AMP))
            a.extend((s, s))
        if sys.byteorder == "big":
            a.byteswap()
        return a.tobytes()

    def _run(self):
        one = self.second()  # FEED_HZ is whole: a second ends where the next begins
        block = AUDIO_RATE // 100 * FRAME_BYTES
        fd = None
        while fd is None and not self.halt.is_set():
            try:
                fd = os.open(self.path, os.O_WRONLY | os.O_NONBLOCK)
            except OSError:  # no reader yet (ENXIO)
                time.sleep(0.05)
        if fd is None:
            return
        with open(fd, "wb", buffering=0) as f:
            t0, sent = time.monotonic(), 0
            while not self.halt.is_set():
                due = int((time.monotonic() - t0 + 0.1) * AUDIO_RATE) * FRAME_BYTES
                if sent >= due:
                    time.sleep(0.005)
                    continue
                at = sent % len(one)
                try:
                    n = f.write(one[at:at + block])
                except (BlockingIOError, BrokenPipeError):
                    time.sleep(0.02)
                    continue
                if n:  # FileIO.write: None when the pipe is full
                    sent += n
                else:
                    time.sleep(0.01)

    def stop(self):
        self.halt.set()
        if self.thread is not None:
            self.thread.join(3)
            check(not self.thread.is_alive(), f"{self.path.name}'s thread did not stop")


class AudioRig:
    """The audio items' world, a context manager. Refuses (Refused: SKIP, before any change)
    unless SERIAL is attached, unlocked, in MODE_NORMAL, the test app(s) are built, `pactl`
    answers and settings.toml has neither app_sound nor pc_microphone off. Then: installs the
    test app(s) and grants them RECORD_AUDIO (never the companion), writes the helper's cap
    file when `cap` is given (before lanternd's restart, so the new helper reads it), makes
    /run/user/<uid>/lantern-test-audio/ (0700) with sink.fifo and source.fifo, reads the
    default sink and source, loads module-pipe-sink `lantern-test-sink` and module-pipe-source
    `lantern-test-source` on them (keeping the ids load-module printed), ends at once (putting
    the defaults back) when either default changed, sets LANTERN_DEBUG_AUDIO_SINK/SOURCE through
    `manager_env` (lanternd restarts) and runs a SinkReader on sink.fifo and a SourceFeeder on
    source.fifo. Its exit (`exit_steps`, one cleanup block, each step guarded) undoes all of it;
    `audio_phone_leftovers` (before lanternd's restart) and `audio_pc_leftovers` (after it) are
    the backstop of the final cleanup and the preflight."""

    def __init__(self, item, cap=None, apps=(TEST_APP,)):
        self.item, self.cap, self.apps = item, cap, tuple(apps)
        self.installed = []
        self.cap_written = False
        self.dir = None
        self.defaults = None
        self.modules = []
        self.env = None
        self.reader = self.feeder = None
        self.settings_path = None
        self.saved_settings = None

    def refuse_unless_ready(self):
        n = self.item
        try:
            check(adb_state() == "device", f"{SERIAL} is not attached over adb")
            missing = [p for p in self.apps if not TEST_APKS[p].is_file()]
            if missing:
                raise Refused(f"item {n}: {', '.join(str(TEST_APKS[p]) for p in missing)} "
                              "missing: build it with `python3 tools/build.py testaudio`")
            locked = device_locked()
            check(locked is not None, "the phone's lock state is unreadable (dumpsys trust)")
            check(not locked, "the phone is locked: unlock it first")
            mode = audio_mode()
            check(mode == "MODE_NORMAL", f"the phone's audio mode is {mode or 'unreadable'} "
                                         "(a call?): rules change only outside a call")
            check(pactl_answers(), "pactl does not answer (PipeWire's pulse server)")
            off = audio_settings_off()
            check(not off, f"{' and '.join(off)} is off in settings.toml: the item can't "
                           "judge sound or microphone")
        except Refused:
            raise
        except Fail as e:
            raise Refused(f"item {n}: {e}")

    def __enter__(self):
        self.refuse_unless_ready()
        self.settings_path = settings_file()
        self.saved_settings = (self.settings_path.read_bytes() if self.settings_path.exists()
                               else None)
        try:
            self.setup()
        except BaseException:
            with cleanup_block():
                # A `with` never calls __exit__ when __enter__ raises: undo everything here.
                self.__exit__(*sys.exc_info())
                raise
        return self

    def setup(self):
        for pkg in self.apps:
            self.installed.append(pkg)  # owed before the install
            adb("install", "-r", str(TEST_APKS[pkg]), timeout=180)
            grant_audio(pkg)
        if self.cap is not None:
            self.cap_written = True
            adb("shell", f"echo {int(self.cap)} > {AUDIO_CAP_FILE}")
        d = real_runtime_dir() / AUDIO_DIR
        if d.exists() and not d.is_symlink():
            shutil.rmtree(d)  # an earlier run's, killed
        self.dir = d
        os.mkdir(d, 0o700)
        os.chmod(d, 0o700)
        os.mkfifo(d / "sink.fifo", 0o600)
        os.mkfifo(d / "source.fifo", 0o600)
        self.defaults = (pactl("get-default-sink").strip(), pactl("get-default-source").strip())
        for args in (("module-pipe-sink", f"sink_name={TEST_SINK}", f"file={d}/sink.fifo"),
                     ("module-pipe-source", f"source_name={TEST_SOURCE}",
                      f"file={d}/source.fifo")):
            self.modules.append(module_id(pactl("load-module", *args, "format=s16le",
                                                "rate=48000", "channels=2")))
        now = (pactl("get-default-sink").strip(), pactl("get-default-source").strip())
        if now != self.defaults:
            if now[0] != self.defaults[0]:
                pactl("set-default-sink", self.defaults[0])
            if now[1] != self.defaults[1]:
                pactl("set-default-source", self.defaults[1])
            raise Fail(f"item {self.item}: loading the test sink and source changed the PC's "
                       "default output or input; put back, the item ends")
        env = manager_env(set={SINK_SEAM: TEST_SINK, SOURCE_SEAM: TEST_SOURCE})
        self.env = env  # M4: owed before the change (a second __exit__ is harmless)
        env.__enter__()  # restores itself when its restart fails
        self.reader = SinkReader(d / "sink.fifo")
        self.reader.start()
        self.feeder = SourceFeeder(d / "source.fifo")
        self.feeder.start()
        note(f"audio rig: {', '.join(self.apps)} installed, {TEST_SINK} and {TEST_SOURCE} "
             f"loaded (modules {self.modules}), lanternd restarted with them")

    def exit_steps(self):
        """The exit, in order. The apps stop first (nothing plays on the phone); settings.toml and
        the cap file are put back before lanternd restarts without the seams (its windows, and so
        its pw-cat children, end then); a default naming a test node is put back while the node
        still exists; only then are the modules unloaded."""
        return [("stop the test apps", self.stop_apps),
                ("restore settings.toml", self.restore_settings),
                ("remove the cap file", self.remove_cap),
                ("put back lanternd's environment", self.put_back_env),
                ("stop the sink reader and the source feeder", self.stop_threads),
                ("put back the default sink and source", self.put_back_defaults),
                ("unload the test sink and source", self.unload),
                ("uninstall the test apps", self.uninstall),
                ("remove the FIFO directory", self.remove_dir)]

    @staticmethod
    def each(things, fn):
        """fn(thing) for every thing, each guarded; raises the collected errors."""
        errors = []
        for t in list(things):
            try:
                fn(t)
            except Exception as e:
                errors.append(f"{t}: {type(e).__name__}: {e}")
        if errors:
            raise Fail("; ".join(errors))

    def stop_apps(self):
        self.each(self.installed, stop_tone)

    def restore_settings(self):
        if self.settings_path is not None:
            put_back_settings(self.settings_path, self.saved_settings)

    def remove_cap(self):
        if self.cap_written:
            adb("shell", "rm", "-f", AUDIO_CAP_FILE)
            self.cap_written = False

    def put_back_env(self):
        env, self.env = self.env, None
        if env is not None:
            env.__exit__(None, None, None)

    def stop_threads(self):
        self.each([t for t in (self.reader, self.feeder) if t is not None], lambda t: t.stop())

    def put_back_defaults(self):
        if self.defaults is None:
            return
        for kind, saved in zip(("sink", "source"), self.defaults):
            now = pactl(f"get-default-{kind}").strip()
            if TEST_NODE.search(now) and now != saved:
                pactl(f"set-default-{kind}", saved)
                note(f"put back the default {kind}")

    def unload(self):
        if not self.modules:
            return
        if not lanternd_off_seams():
            # M2: an unload now would move a live player or capture of lanternd's to his
            # default output or input.
            raise Fail(left_loaded(self.modules))

        def one(mid):
            pactl("unload-module", str(mid))
            self.modules.remove(mid)
        self.each(self.modules, one)

    def uninstall(self):
        def one(pkg):
            uninstall_test_app(pkg)
            self.installed.remove(pkg)
        self.each(self.installed, one)

    def remove_dir(self):
        if self.dir is not None and self.dir.exists():
            shutil.rmtree(self.dir)

    def __exit__(self, *exc):
        with cleanup_block():
            cleanup(exc[0] is None, *self.exit_steps())
            return False


def left_loaded(ids):
    """The line for test modules left loaded because lanternd could not be shown off the seams:
    what is left and how to remove it."""
    return (f"left {TEST_SINK}/{TEST_SOURCE} loaded (module(s) {', '.join(map(str, ids))}): "
            "lanternd may still run with the audio seams. Remove them with `systemctl --user "
            f"unset-environment {SINK_SEAM} {SOURCE_SEAM}` and `systemctl --user restart {UNIT}`, "
            "then `pactl unload-module <id>` for each")


def audio_phone_leftovers():
    """Backstop, phone half (run before the final cleanup's and the preflight's lanternd
    restart, so his next helper session never reads a leftover cap): uninstalls both test apps
    and removes the cap file. Each step guarded; returns one line per thing removed or left."""
    lines = []
    for pkg in TEST_APPS:
        try:
            if uninstall_test_app(pkg):
                lines.append(f"uninstalled {pkg} from {SERIAL}")
        except Exception as e:
            lines.append(f"could not check or uninstall {pkg} on {SERIAL}: {e}")
    try:
        out = adb("shell", f"if [ -e {AUDIO_CAP_FILE} ]; then rm -f {AUDIO_CAP_FILE}; "
                           "echo removed; fi")
        if "removed" in out:
            lines.append(f"removed {AUDIO_CAP_FILE} from {SERIAL}")
    except Exception as e:
        lines.append(f"could not check or remove {AUDIO_CAP_FILE} on {SERIAL}: {e}")
    return lines


def audio_pc_leftovers():
    """Backstop, PC half (run after that restart): unloads every module whose arguments name
    the test sink or source, only once lanternd runs without the seams (M2), and removes the
    FIFO directory. Each step guarded; returns one line per thing removed or left."""
    lines = []
    try:
        ids = test_module_ids(pactl("list", "short", "modules"))
        if ids and not lanternd_off_seams():
            lines.append(left_loaded(ids))  # M2
            ids = []
        for mid in ids:
            try:
                pactl("unload-module", str(mid))
                lines.append(f"unloaded module {mid} ({TEST_SINK} or {TEST_SOURCE})")
            except Exception as e:
                lines.append(f"could not unload module {mid}: {e}")
    except Exception as e:
        lines.append(f"could not list PipeWire's modules for {TEST_SINK}/{TEST_SOURCE}: {e}")
    try:
        d = real_runtime_dir() / AUDIO_DIR
        if d.exists() and not d.is_symlink():
            shutil.rmtree(d)
            lines.append(f"removed {d}")
    except Exception as e:
        lines.append(f"could not remove the FIFO directory: {e}")
    return lines


SETTINGS_OWED = "audio_settings_owed"  # the suite state file's key (M7)


def owe_settings(saved_file, wrote):
    """M7, before each edit item 57 makes to settings.toml: its original bytes (`saved_file`;
    None: absent) and every exact content the item is about to write (`wrote`, appended to those
    already recorded, N2) are in the suite's state file, so a run killed mid-item is healed by
    the next preflight, and only while the file still holds what the item wrote. A state file
    that can't be read is never overwritten: the item fails first."""
    path = suite_state_file()
    state, why = read_suite_state(path)
    if state is None:
        raise Fail(f"the suite's state file {path} is {why}; not editing settings.toml")
    old = state.get(SETTINGS_OWED)
    written = list(old["wrote"]) if isinstance(old, dict) and isinstance(
        old.get("wrote"), list) else []
    written.append(base64.b64encode(wrote).decode())
    rec = ({"absent": True} if saved_file is None
           else {"absent": False, "b64": base64.b64encode(saved_file).decode()})
    rec["wrote"] = written
    write_suite_state(path, dict(state, **{SETTINGS_OWED: rec}))


def settings_paid():
    """settings.toml is his again: the record is dropped."""
    path = suite_state_file()
    state, why = read_suite_state(path)
    if state is None:
        raise Fail(f"the suite's state file {path} is {why}")
    if SETTINGS_OWED in state:
        write_suite_state(path, {k: v for k, v in state.items() if k != SETTINGS_OWED})


def owed_settings_bytes(rec):
    """(True, original bytes or None, [bytes the item wrote]) for a valid record, (False, None,
    []) otherwise."""
    bad = (False, None, [])
    if not isinstance(rec, dict) or not isinstance(rec.get("wrote"), list) \
            or not all(isinstance(w, str) for w in rec["wrote"]):
        return bad
    try:
        wrote = [base64.b64decode(w, validate=True) for w in rec["wrote"]]
        if rec.get("absent") is True and set(rec) == {"absent", "wrote"}:
            return True, None, wrote
        if rec.get("absent") is False and set(rec) == {"absent", "b64", "wrote"} \
                and isinstance(rec["b64"], str):
            return True, base64.b64decode(rec["b64"], validate=True), wrote
    except ValueError:
        pass
    return bad


def heal_settings():
    """Preflight: settings.toml put back from the record a killed item 57 left (then dropped);
    an invalid record is dropped untouched. Returns the lines to print."""
    path = suite_state_file()
    state, why = read_suite_state(path)
    if state is None:
        return [f"the suite's state file {path} is {why}; settings.toml not checked"]
    if SETTINGS_OWED not in state:
        return []
    ok, saved, wrote = owed_settings_bytes(state[SETTINGS_OWED])
    if not ok:
        settings_paid()
        return ["dropped an invalid settings.toml record from the suite's state file (not "
                "acted on)"]
    path = settings_file()
    now = path.read_bytes() if path.exists() else None
    if now == saved:
        settings_paid()
        return []
    if now is None or now not in wrote:
        # N2: changed since (his tray, his edit): his later choices are never overwritten.
        settings_paid()
        return ["settings.toml changed after item 57 of an earlier, killed run edited it: not "
                "put back; check app_sound and pc_microphone in it (the tray's rows 18 and 19)"]
    put_back_settings(path, saved)
    settings_paid()
    return ["put back settings.toml as item 57 found it (an earlier run was killed during it)"]

# --- Plan 8a: the agent connection (`lantern mcp`) -------------------------------------------

MCP_CALL_WAIT = 40  # s: the longest a tool call may take (lantern mcp's own limits are shorter)
MCP_PROTOCOL = "2025-06-18"
MCP_CLOSE_WAIT = 3  # s lantern mcp gets to exit after its stdin closed; then it is killed
# Item 44: the setting is read within this long after a tree read (the connection is held 2 s
# after the last read), and again this long after it (released by then).
A11Y_DURING = 1.0
A11Y_SETTLE = 3.0
# Item 49: a holder started while Lantern's connection is still attached crashes at start (S9),
# so it waits for the release: the setting back to its original and this long since the last read.
UI_RELEASED_AFTER = 3.0
UI_DUMP_44 = "/data/local/tmp/lantern-ui-44.xml"
# Item 45: Settings' top-page entries that open a sub-page and change nothing (spike S9's TARGETS).
TARGETS = ("Battery", "Storage")
# Item 45: when no target is on-screen (offscreen in a window shorter than the page, or not laid
# out at all), the agent scrolls the content up this many times at most, SCROLL_NOTCHES_45 wheel notches each at
# the window's centre, reading the tree after each.
SCROLLS_45 = 6
SCROLL_NOTCHES_45 = 3
TEXT_46 = "lantern agent 46 ✓"
TEXT_50 = "lantern agent 50"
# Item 50: how long the phone's focused display must read his window's display after the agent
# window's map (the move-back is allowed this long first), and how often it is read.
HOLD_WAIT = 5.0
HOLD_FOR = 2.0
HOLD_EVERY = 0.5
# Item 47: "his" window's input, one step every 2 s (the window's DEBUG_STEP).
HIS_STEPS = "scroll:0.5,0.5,-1;scroll:0.5,0.5,1;scroll:0.5,0.5,-1;scroll:0.5,0.5,1"
HIS_QUIET = 4.0  # s after his last step: lanternd's 3 s pause is over
# When (time.time()) an earlier item's window last sent a synthetic input step to the phone, if
# one did (item 47): lanternd pauses agents there for 3 s after it, so later agent items wait
# until HIS_QUIET s after it before their first agent call (wait_after_synthetic_steps).
LAST_SYNTHETIC_STEP = None
HIS_SETTLE = 0.5  # s after his first step is logged before the agent's tap (well inside the pause)

# What the agent items read, kept for the run (never printed): accessibility_enabled as it was
# before the suite's first agent tree read, and when the last one ended (time.monotonic()).
A11Y_ORIGINAL = None
LAST_TREE_READ = None
# `lantern open` processes an agent item's open_app made lanternd start ({pid: argv}): the final
# cleanup stops any still running.
AGENT_PIDS = {}
# Item 49's holders: the phone pids their own shell printed (owed a kill until pidof no longer
# lists them) and the local `adb shell` children that run them (owed a terminate and a reap).
# Nothing else is ever killed (J1).
HOLDER_PIDS = set()
HOLDERS = []
# The holder's phone command: its shell prints its own pid, then becomes uiautomator (`exec`
# keeps the pid); the events (screen text) go to /dev/null on the phone, never to the PC.
HOLDER_SHELL = "echo $$; exec uiautomator events >/dev/null 2>&1"
HOLDER_START_WAIT = 15  # s for the holder's shell to print its pid
# F2: the phone settings a UiAutomation connection changes or makes Android write. Android turns
# accessibility_enabled on while it is attached, and restores accelerometer_rotation and
# user_rotation itself at each detach (the helper writes none of them). Items 44-49 read all
# three before and after, and fail if one differs from its before value at the end.
KEPT_SETTINGS = (("secure", "accessibility_enabled"), ("system", "accelerometer_rotation"),
                 ("system", "user_rotation"))
KEPT_WAIT = 5.0  # s after the release for them to read as before
KEPT_CONFIRM = 0.5  # s between a matching read and the read that confirms it


def note_synthetic_steps(window):
    """After `window` (a Window with LANTERN_DEBUG_INPUT steps) is closed: its last step's time
    becomes LAST_SYNTHETIC_STEP. A log that can't be read counts as a step now (the window was
    just closed, so it sent none later)."""
    global LAST_SYNTHETIC_STEP
    try:
        sent = debug_steps_sent(window)
    except Exception:
        sent = [time.time()]
    if sent:
        last = max(sent)
        LAST_SYNTHETIC_STEP = last if LAST_SYNTHETIC_STEP is None else max(LAST_SYNTHETIC_STEP, last)


def wait_after_synthetic_steps():
    """Before an agent item's first agent call: sleeps until HIS_QUIET s after an earlier item's
    last synthetic step (lanternd's pause after his input is over by then); no sleep when no
    earlier item sent one or it is long past."""
    if LAST_SYNTHETIC_STEP is None:
        return
    left = LAST_SYNTHETIC_STEP + HIS_QUIET - time.time()
    if left > 0:
        note(f"waiting {left:.1f} s: an earlier item's input paused agents on the phone")
        time.sleep(left)


class McpClient:
    """`lantern mcp` on pipes (argument vector `[LANTERN, "mcp"]`), as an AI agent runs it: one
    JSON-RPC 2.0 request per line on its stdin, answers matched by id on its stdout, its logs in
    the item's own file. Nothing it sends or gets is ever printed: tree texts and pictures stay
    in memory. Use it as a context manager (or `start()`/`close()` in a cleanup step)."""

    def __init__(self, tag):
        self.log = LOG_DIR / f"{tag}-mcp.log"
        self.p = None
        self.f = None
        self.next_id = 1
        self.lines = None
        self.early = {}

    def __enter__(self):
        self.start()
        return self

    def __exit__(self, *exc):
        with cleanup_block():
            self.close()

    def start(self):
        import queue
        env = dict(os.environ, LANTERN_LOG="info", NO_COLOR="1")
        self.f = open(self.log, "w")
        self.p = subprocess.Popen([LANTERN, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=self.f, env=env, text=True, encoding="utf-8")
        self.lines = queue.Queue()
        out, lines = self.p.stdout, self.lines

        def pump():
            for line in out:
                lines.put(line)
            lines.put(None)
        threading.Thread(target=pump, daemon=True).start()
        reply = self.request("initialize", {"protocolVersion": MCP_PROTOCOL, "capabilities": {},
                                            "clientInfo": {"name": "device_test", "version": "1"}})
        check("result" in reply, "lantern mcp refused initialize")
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def _send(self, msg):
        try:
            self.p.stdin.write(json.dumps(msg) + "\n")
            self.p.stdin.flush()
        except (OSError, ValueError):
            raise Fail("lantern mcp is gone (its stdin is closed)")

    def request(self, method, params, timeout=None):
        """The answer (a dict) to request `method` within `timeout` s (MCP_CALL_WAIT); other ids'
        answers are kept for theirs."""
        import queue
        timeout = MCP_CALL_WAIT if timeout is None else timeout
        rid = self.next_id
        self.next_id += 1
        self._send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
        if rid in self.early:
            return self.early.pop(rid)
        deadline = time.monotonic() + timeout
        while True:
            left = deadline - time.monotonic()
            if left <= 0:
                raise Fail(f"lantern mcp: no answer to {method} within {timeout} s")
            try:
                line = self.lines.get(timeout=left)
            except queue.Empty:
                continue
            if line is None:
                raise Fail(f"lantern mcp exited (log {self.log.name})")
            try:
                msg = json.loads(line)
            except ValueError:
                raise Fail("lantern mcp wrote a line that is not JSON-RPC")  # never printed
            if msg.get("id") == rid:
                return msg
            self.early[msg.get("id")] = msg

    def call(self, name, timeout=None, **args):
        """Tool `name` with `args`: (ok, body). body is the first text item's JSON (for an error
        `{"error", "message", "retry_ms"?}`); a screenshot's PNG (base64) is in body["png"]."""
        reply = self.request("tools/call", {"name": name, "arguments": args}, timeout)
        if "error" in reply:
            raise Fail(f"lantern mcp: {name}: protocol error {reply['error'].get('code')}")
        result = reply["result"]
        body = {}
        for item in result.get("content", []):
            if item.get("type") == "text" and not body:
                body = json.loads(item["text"])
            elif item.get("type") == "image":
                body["png"] = item.get("data", "")
        if "png" in body and not result.get("isError"):
            # The image comes first: merge the text item that follows it.
            texts = [i for i in result["content"] if i.get("type") == "text"]
            if texts:
                body.update(json.loads(texts[0]["text"]))
        return not result.get("isError"), body

    def close(self):
        if self.p is None:
            return
        try:
            if self.p.stdin:
                self.p.stdin.close()
        except OSError:
            pass
        try:
            self.p.wait(MCP_CLOSE_WAIT)
        except subprocess.TimeoutExpired:
            self.p.kill()
            self.p.wait(3)
        if self.f:
            self.f.close()


def tool_refusal(body):
    """A tool error as `code: message` (lanternd's and lantern mcp's messages carry no screen
    or typed text)."""
    return f"{body.get('error')}: {body.get('message')}"


def tool_ok(mcp, name, **args):
    """Tool `name` that must succeed: its body."""
    ok, body = mcp.call(name, **args)
    check(ok, f"{name}: {tool_refusal(body)}")
    return body


def a11y_enabled(serial=None):
    """`settings get secure accessibility_enabled` (read only; Lantern never writes it)."""
    return adb("shell", "settings", "get", "secure", "accessibility_enabled",
               serial=serial).strip()


def kept_settings(serial=None):
    """{key: value} of KEPT_SETTINGS (read only; values are small numbers or `null`)."""
    return {key: adb("shell", "settings", "get", ns, key, serial=serial).strip()
            for ns, key in KEPT_SETTINGS}


def wait_ui_released():
    """Sleeps until UI_RELEASED_AFTER s since the run's last agent tree read (Lantern's
    UiAutomation connection is held 2 s after a read)."""
    if LAST_TREE_READ is not None:
        time.sleep(max(0.0, LAST_TREE_READ + UI_RELEASED_AFTER - time.monotonic()))


def settings_before(serial=None):
    """KEPT_SETTINGS as they were before Lantern attached, for check_settings_kept: the run's
    original accessibility_enabled (an earlier item's read may still be attached now), and the
    rotation keys read once that connection is released (its detach writes them)."""
    wait_ui_released()
    original = a11y_original()
    if LAST_TREE_READ is not None:
        wait_until("Lantern's UiAutomation connection released before the item", KEPT_WAIT,
                   lambda: a11y_enabled(serial) == original, interval=0.5)
    return {key: original if key == "accessibility_enabled"
            else adb("shell", "settings", "get", ns, key, serial=serial).strip()
            for ns, key in KEPT_SETTINGS}


def check_settings_kept(before, serial=None):
    """At the end of an agent item: once Lantern's UiAutomation connection is released
    (UI_RELEASED_AFTER since the run's last tree read), every KEPT_SETTINGS key reads as in
    `before` (from settings_before) within KEPT_WAIT s, twice KEPT_CONFIRM s apart (Android
    restores the rotation keys just after it turns accessibility_enabled off); else Fail naming
    each changed key with both values. A `before` without a value for every key is refused."""
    keys = [key for _, key in KEPT_SETTINGS]
    if sorted(before) != sorted(keys) or not all(before.values()):
        raise Fail(f"can't judge the phone settings: no before value for "
                   f"{[k for k in keys if not before.get(k)]} (a suite bug)")
    wait_ui_released()
    deadline = time.monotonic() + KEPT_WAIT
    while True:
        now = kept_settings(serial)
        if now == before:
            time.sleep(KEPT_CONFIRM)
            now = kept_settings(serial)
        if now == before:
            note("phone settings as before the item: " + ", ".join(
                f"{k}={v}" for k, v in now.items()))
            return
        if time.monotonic() >= deadline:
            changed = ", ".join(f"{k} {before[k]!r} -> {now.get(k)!r}" for k in before
                                if now.get(k) != before[k])
            raise Fail(f"phone settings differ at the end of the item: {changed}")
        time.sleep(0.5)


def a11y_original():
    """accessibility_enabled as it was before the suite's first agent tree read (read now if
    there was none yet)."""
    global A11Y_ORIGINAL
    if A11Y_ORIGINAL is None:
        A11Y_ORIGINAL = a11y_enabled()
    return A11Y_ORIGINAL


def read_tree(mcp, win):
    """An agent `read_tree` of window `win`: (ok, body). Records the setting's original before
    the run's first one and when each one ended."""
    global LAST_TREE_READ
    a11y_original()
    try:
        return mcp.call("read_tree", window=win)
    finally:
        with cleanup_block():
            LAST_TREE_READ = time.monotonic()


def tree_texts(tree):
    """Every element's text and description (compared in memory, never printed)."""
    out = set()
    for e in tree.get("elements", []):
        for k in ("text", "desc"):
            if e.get(k):
                out.add(e[k])
    return out


def element_with_text(tree, wants, visible=False):
    """The id of the first element whose text is wants[0], else wants[1], ...; None. With
    `visible`, elements read_tree marks offscreen (no visible area: a tap is refused) are
    skipped."""
    for want in wants:
        for e in tree.get("elements", []):
            if e.get("text") == want and not (visible and e.get("offscreen")):
                return e["id"]
    return None


def editable_element(tree):
    """The id of the first editable element, or None."""
    for e in tree.get("elements", []):
        if "editable" in e.get("flags", []):
            return e["id"]
    return None


def page_changed(texts, top):
    """A tree's texts are another page's: fewer than half of the top page's are on it."""
    return bool(top) and len(texts & top) * 2 < len(top)


def top_page_again(texts, top):
    """The top page again: at least 90% of its texts (a summary such as the battery level may
    have changed meanwhile)."""
    return bool(top) and len(texts & top) * 10 >= len(top) * 9


def video_size(w, h):
    """The captured video size of a w x h display (align16 down, as lanternd's `video_size`)."""
    align = lambda v: v if v < 16 else v & ~15
    return align(w), align(h)


def png_size(b64):
    """(width, height) from a base64 PNG's IHDR (only the header is decoded); None if it is not a
    PNG."""
    import base64
    head = base64.b64decode(b64[:44] + "=" * (-len(b64[:44]) % 4))
    if head[:8] != b"\x89PNG\r\n\x1a\n" or head[12:16] != b"IHDR":
        return None
    return int.from_bytes(head[16:20], "big"), int.from_bytes(head[20:24], "big")


def focused_app_display0(text):
    """The `mFocusedApp=` line of display 0's section of `dumpsys window displays` (compared,
    never printed), or None."""
    display = None
    for line in text.splitlines():
        m = re.search(r"Display: mDisplayId=(\d+)", line)
        if m:
            display = int(m.group(1))
            continue
        if display == 0 and "mFocusedApp=" in line:
            return line.strip()
    return None


def display0_focus():
    return focused_app_display0(adb("shell", "dumpsys", "window", "displays", timeout=30))


def top_focused_of(dump):
    """`mTopFocusedDisplayId` of a `dumpsys window` text (the phone's focused display, where
    keys and the Lantern keyboard go), or None."""
    m = re.search(r"mTopFocusedDisplayId=(\d+)", dump or "")
    return int(m.group(1)) if m else None


def top_focused_display(serial=None):
    return top_focused_of(adb("shell", "dumpsys", "window", timeout=30, serial=serial))


# The helper's outcome line of an agent's `type_text` (design amendment 21: the text is set
# through UI automation): the window id, an outcome word or an exception's class, and a time;
# never the text. Whole lines only.
UI_TYPE_LINE = re.compile(r"^ui: type win=(\d+) (done|no_field|not_applied|session_ended"
                          r"|no window|failed \([\w.$]+\))(?: ms=\d+)?$")
# The companion's keyboard commit lines (`ime op=commit ok=… len=…`, `ime op=commit dropped …`):
# an agent's `type_text` must cause none (amendment 21: the keyboard takes no part).
KEYBOARD_COMMIT = re.compile(r"^ime op=commit ")


def ui_type_outcomes(lines, win):
    """The outcomes of the helper's whole `ui: type` lines for window `win` in `lines`
    ((epoch, message), logcat_since's), in order."""
    out = []
    for _, msg in lines:
        m = UI_TYPE_LINE.match(msg)
        if m and int(m.group(1)) == win:
            out.append(m.group(2))
    return out


def keyboard_commits(lines):
    """How many of `lines` ((epoch, message)) are the companion's keyboard commits."""
    return sum(1 for _, msg in lines if KEYBOARD_COMMIT.match(msg))


def through_ui_automation(since, win):
    """Fails unless window `win`'s last `ui: type` line of the helper since phone time `since`
    says `done` and the companion logged no keyboard commit since then (amendment 21)."""
    outcomes = ui_type_outcomes(logcat_since(since, ["lantern"]), win)
    check(outcomes[-1:] == ["done"], f"the helper logged no `ui: type win={win} done` (its type "
                                     f"lines for that window: {outcomes}): the text did not come "
                                     f"through UI automation")
    commits = keyboard_commits(logcat_since(since, ["LanternCompanion"]))
    check(not commits, f"the Lantern keyboard committed {commits} time(s) during the agent's "
                       f"type: the text went through the keyboard")
    note(f"through UI automation: `ui: type win={win} done`, no keyboard commit")


def timeline_lines(marks, lines, since, tail=40):
    """Item 50's timeline: every mark ((phone time, text): its focused-display reads) and the last
    `tail` whole `ui: type` lines of the helper in `lines` at or after `since`, in time order, ms
    from `since`. Nothing else of the log is printed."""
    events = [(at, "timeline", text) for at, text in marks]
    helper = [(at, msg) for at, msg in lines if at >= since and UI_TYPE_LINE.match(msg)]
    events += [(at, "helper", msg) for at, msg in helper[-tail:]]
    events.sort(key=lambda e: e[0])
    return [f"{kind}: +{round((at - since) * 1000)} ms {text}" for at, kind, text in events]


def lantern_open_pids(procs, pkg, serial=None):
    """The `lantern open --phone <serial> … <pkg>` processes in `procs` ({pid: argv})."""
    serial = serial or SERIAL
    found = {}
    for pid, argv in sorted(procs.items()):
        if (len(argv) >= 4 and Path(argv[0]).name == "lantern" and argv[1] == "open"
                and argv[-1] == pkg and "--phone" in argv
                and argv[argv.index("--phone") + 1:argv.index("--phone") + 2] == [serial]):
            found[pid] = argv
    return found


def update_agent_owed(change):
    """Applies `change` (a function on the `agent_owed` dict: {"dumps": [serial], "windows":
    [record]}) to the suite's state file (the one --restore-permissions uses), so what an agent
    item still owes is known to the next run's cleanup when this run was killed. A state file
    that can't be read is never overwritten (Fail); the write is atomic (write_suite_state)."""
    path = suite_state_file()
    state, why = read_suite_state(path)
    if state is None:
        raise Fail(f"the suite's state file {path} is {why}; not writing to it")
    owed = state.get("agent_owed")
    owed = dict(owed) if isinstance(owed, dict) else {}
    for k in ("dumps", "windows"):
        owed[k] = list(owed[k]) if isinstance(owed.get(k), list) else []
    change(owed)
    write_suite_state(path, dict(state, agent_owed=owed))


def is_int(v):
    return isinstance(v, int) and not isinstance(v, bool)


def valid_window_record(rec):
    """A window record a later run may act on: {key, item, serial: str, pkg: Settings', the
    companion's or the audio test app's exact package, lanternd: int, ids: [int]} and nothing
    else."""
    return (isinstance(rec, dict) and set(rec) == {"key", "item", "serial", "pkg", "lanternd",
                                                   "ids"}
            and isinstance(rec["key"], str) and isinstance(rec["item"], str)
            and isinstance(rec["serial"], str) and rec["serial"]
            and rec["pkg"] in (SETTINGS, COMPANION, TEST_APP) and is_int(rec["lanternd"])
            and isinstance(rec["ids"], list) and all(is_int(i) for i in rec["ids"]))


def read_agent_owed():
    """The state file's `agent_owed`: {"dumps": [serial], "windows": [record], "invalid": n}
    with only valid entries (a dump serial a non-empty string, a window record as
    valid_window_record); "invalid" counts the rest, which is never acted on."""
    state, why = read_suite_state(suite_state_file())
    if state is None:
        raise Fail(f"the suite's state file is {why}")
    owed = state.get("agent_owed") if isinstance(state.get("agent_owed"), dict) else {}
    dumps = owed.get("dumps", [])
    windows = owed.get("windows", [])
    dumps = dumps if isinstance(dumps, list) else [None]  # not a list: one invalid entry
    windows = windows if isinstance(windows, list) else [None]
    good_dumps = [d for d in dumps if isinstance(d, str) and d]
    good_windows = [w for w in windows if valid_window_record(w)]
    return {"dumps": good_dumps, "windows": good_windows,
            "invalid": len(dumps) - len(good_dumps) + len(windows) - len(good_windows)}


def lanternd_pid():
    """lanternd's MainPID ("" or "0" when it is not running). A window belongs to one lanternd
    run: a restart closes every window."""
    return systemctl("show", "-p", "MainPID", "--value", UNIT).strip()


def window_ids(mcp, pkg, serial=None):
    """The ids of `pkg`'s Lantern windows on `serial` (default SERIAL), from list_windows."""
    serial = serial or SERIAL
    body = tool_ok(mcp, "list_windows", serial=serial)
    return sorted(w["win"] for w in body.get("windows", [])
                  if w.get("pkg") == pkg and w.get("serial", serial) == serial)


def set_record_ids(key, ids):
    """The state file's window record `key` now owes exactly `ids` (dropped when empty)."""
    def change(o):
        for rec in list(o["windows"]):
            if isinstance(rec, dict) and rec.get("key") == key:
                if ids:
                    rec["ids"] = sorted(ids)
                else:
                    o["windows"].remove(rec)
    update_agent_owed(change)


def agent_open(mcp, pkg, owed, item="an agent item"):
    """An agent `open_app` of `pkg` on SERIAL: (window id, reused). Before it is sent, the ids of
    `pkg`'s windows on SERIAL (list_windows) are kept in the item's `owed` entry (its before-set,
    in memory only: only this item's own cleanup closes by it), and a record without ids is
    written to the state file (item, phone, package, lanternd's pid). The answer's window id is
    then recorded exactly; a later run closes only exact recorded ids. The `lantern open` process
    lanternd started is also recorded (AGENT_PIDS)."""
    now = lanternd_pid()
    rec = {"key": f"{os.getpid()}-{time.monotonic_ns()}", "item": str(item), "serial": SERIAL,
           "pkg": pkg, "lanternd": int(now) if now.isdigit() else 0, "ids": []}
    entry = dict(rec, before=window_ids(mcp, pkg))
    update_agent_owed(lambda o: o["windows"].append(rec))
    owed.append(entry)
    before = lantern_open_pids(proc_cmdlines(), pkg)
    body = tool_ok(mcp, "open_app", serial=SERIAL, package=pkg)
    win, reused = body["win"], body["reused"]
    if not reused:
        entry["ids"] = [win]
        set_record_ids(rec["key"], [win])
        for pid, argv in lantern_open_pids(proc_cmdlines(), pkg).items():
            if pid not in before:
                AGENT_PIDS[pid] = argv
    else:
        set_record_ids(rec["key"], [])
    note(f"open_app {pkg}: window {win}" + (" (reused)" if reused else ""))
    return win, reused


def close_agent_window(mcp, win):
    """close_window of a window the item opened; it must be gone from `lantern status`."""
    body = tool_ok(mcp, "close_window", window=win)
    check(body.get("win") == win, f"close_window answered for window {body.get('win')}")
    wait_until(f"window {win} gone", 10,
               lambda: all(w.get("id") != win for w in status().get("windows", [])),
               interval=0.3)


def close_windows(mcp, ids, key):
    """Closes each of `ids` (guarded on its own); the state file's record `key` keeps exactly
    the ids whose close failed. Raises the collected errors."""
    errors, left = [], []
    for win in ids:
        try:
            close_agent_window(mcp, win)
            note(f"closed window {win}")
        except Exception as e:
            errors.append(f"window {win}: {e}")
            left.append(win)
    set_record_ids(key, left)
    if errors:
        raise Fail("; ".join(errors))


def close_new_windows(mcp, entry):
    """The item's own cleanup (same run): every window of the entry's package on its phone that
    is not in its before-set is closed. Those exact ids (this run's list_windows diff) are
    recorded first, so a later run closes only them if this run is killed or a close fails."""
    new = [w for w in window_ids(mcp, entry["pkg"], entry["serial"])
           if w not in entry["before"]]
    set_record_ids(entry["key"], new)
    close_windows(mcp, new, entry["key"])


def agent_window_steps(get_mcp, owed):
    """Cleanup steps: close the new windows of each entry the item owes (`owed`: the list
    agent_open appends to), then stop its `lantern mcp`. Each step guarded on its own."""
    steps = []
    for entry in list(owed):
        steps.append((f"close new {entry['pkg']} windows",
                      lambda entry=entry: get_mcp() and close_new_windows(get_mcp(), entry)))
    steps.append(("stop lantern mcp", lambda: get_mcp() and get_mcp().close()))
    return steps


def owe_dump():
    update_agent_owed(lambda o: o["dumps"].append(SERIAL) if SERIAL not in o["dumps"] else None)


def delete_dump(serial=None):
    """`rm -f` of item 44's dump file (that exact path only) on `serial`; then it is no longer
    owed."""
    serial = serial or SERIAL
    adb("shell", "rm", "-f", UI_DUMP_44, serial=serial)
    update_agent_owed(lambda o: o["dumps"].remove(serial) if serial in o["dumps"] else None)


def heal_agent_leftovers():
    """Final cleanup backstop (also for an earlier run that was killed): item 44's dump file is
    deleted on each phone it is owed on; each window record closes only its exact recorded ids
    that are still its package on its phone, through a fresh `lantern mcp`, while the same
    lanternd runs (after a restart its windows are gone and the record is dropped). A record
    without ids (open_app's answer lost and no cleanup diff) is warned about and dropped, never
    closed by guess; an invalid entry likewise. Each step guarded; returns the warnings."""
    warnings = []
    owed = read_agent_owed()
    if owed["invalid"]:
        warnings.append(f"dropped {owed['invalid']} invalid agent record(s) from the suite's "
                        "state file (not acted on)")
        keep = owed["dumps"], owed["windows"]
        update_agent_owed(lambda o: o.update(dumps=list(keep[0]), windows=list(keep[1])))
    for serial in owed["dumps"]:
        try:
            delete_dump(serial)
            print(f"deleted item 44's dump file on {serial}", flush=True)
        except Exception as e:
            warnings.append(f"could not delete {UI_DUMP_44} on {serial}: {e}")
    if not owed["windows"]:
        return warnings
    mcp = None
    try:
        now = lanternd_pid()
        now = int(now) if now.isdigit() else 0
        for rec in owed["windows"]:
            try:
                if not rec["ids"]:
                    warnings.append(f"item {rec['item']} left a window record without window "
                                    f"ids on {rec['serial']}; nothing closed, record dropped")
                    set_record_ids(rec["key"], [])
                    continue
                if now == 0 or rec["lanternd"] != now:
                    set_record_ids(rec["key"], [])
                    continue
                if mcp is None:
                    mcp = McpClient("agent-backstop")
                    mcp.start()
                listed = window_ids(mcp, rec["pkg"], rec["serial"])
                close_windows(mcp, [w for w in rec["ids"] if w in listed], rec["key"])
            except Exception as e:
                warnings.append(f"could not close item {rec['item']}'s windows: {e}")
    finally:
        with cleanup_block():
            if mcp is not None:
                mcp.close()
    return warnings


def stop_agent_windows():
    """Final cleanup: every `lantern open` an agent item caused that still runs (same pid and
    argument vector) is stopped."""
    procs = proc_cmdlines()
    for pid, argv in sorted(AGENT_PIDS.items()):
        if procs.get(pid) == argv:
            try:
                os.kill(pid, signal.SIGTERM)
                print(f"stopped an agent-opened window (pid {pid})", flush=True)
            except OSError as e:
                print(f"WARNING: could not stop pid {pid}: {e}", flush=True)
    AGENT_PIDS.clear()


def uiautomator_pids(serial=None):
    """The phone's `uiautomator` pids (`pidof uiautomator`): a set, empty when none runs. A read
    that can't tell (adb failing, timing out, an odd answer) raises Fail ("cannot tell"); it is
    never taken for "none"."""
    args = ["adb", "-s", serial or SERIAL, "shell", "pidof", "uiautomator"]
    try:
        r = subprocess.run(args, capture_output=True, text=True, timeout=20)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise Fail(f"cannot tell which uiautomator runs (adb pidof: {type(e).__name__})")
    words = r.stdout.split()
    if r.returncode == 0 and words and all(w.isdigit() for w in words):
        return {int(w) for w in words}
    if r.returncode == 1 and not words and not r.stderr.strip():
        return set()
    raise Fail(f"cannot tell which uiautomator runs (adb pidof exit {r.returncode})")


def first_line(stream, timeout):
    """The first line `stream` gives within `timeout` s ("" at EOF or when it gives none)."""
    import select
    ready, _, _ = select.select([stream], [], [], timeout)
    return stream.readline() if ready else ""


def start_holder(serial=None):
    """Another tool holding UiAutomation: `uiautomator events` started through HOLDER_SHELL.
    Returns (the local `adb shell` child, the holder's phone pid as its own shell printed it).
    Both are owed (HOLDERS, HOLDER_PIDS) before anything else can fail."""
    p = subprocess.Popen(["adb", "-s", serial or SERIAL, "shell", HOLDER_SHELL],
                         stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                         stderr=subprocess.DEVNULL, text=True)
    HOLDERS.append(p)
    line = first_line(p.stdout, HOLDER_START_WAIT).strip()
    check(line.isdigit(), "the uiautomator holder's shell printed no pid")
    HOLDER_PIDS.add(int(line))
    return p, int(line)


def kill_phone_pid(pid, serial=None):
    """`kill <pid>` on the phone; a pid already gone ("No such process") is not an error."""
    try:
        adb("shell", "kill", str(pid), serial=serial)
    except Fail as e:
        if "No such process" not in str(e):
            raise


def end_local(child):
    """Terminates (then kills) and reaps a local child; forgets it in HOLDERS."""
    if child is None:
        return
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(3)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait(3)
    if child in HOLDERS:
        HOLDERS.remove(child)


def stop_holders():
    """Every holder this run started and still owes: each phone pid its shell printed is killed
    while pidof lists it and forgotten only once pidof no longer does (an unreadable pidof keeps
    it owed); every local `adb shell` child is terminated and reaped whatever happened before.
    Nothing else is killed (J1)."""
    errors = []
    for pid in sorted(HOLDER_PIDS):
        try:
            if pid in uiautomator_pids():
                kill_phone_pid(pid)
                note(f"killed the uiautomator holder (pid {pid})")
            wait_until(f"the holder (pid {pid}) gone", 5, lambda: pid not in uiautomator_pids(),
                       interval=0.3)
            HOLDER_PIDS.discard(pid)
        except Exception as e:
            errors.append(f"holder pid {pid}: {e}")
    for child in list(HOLDERS):
        try:
            end_local(child)
        except Exception as e:
            errors.append(f"local adb child: {e}")
    if errors:
        raise Fail("; ".join(errors))


def active_class():
    """The resourceClass of KWin's active window (compared, never printed)."""
    lines = kwin(ACTIVE, "lantern_active")
    check(lines and lines[0].startswith("active="), "KWin did not report its active window")
    return lines[0][len("active="):]


def settings_windows(st, serial=None):
    serial = serial or SERIAL
    return [w for w in st.get("windows", [])
            if w.get("pkg") == SETTINGS and w.get("phone", serial) == serial]


def companion_ready_with_test_screen(timeout=30):
    """The companion ready on the current link (every new link resets the test screen), then the
    test screen enabled and listed."""
    _, secs = wait_until("companion ready on the current link", timeout,
                         lambda: (s := status()).get("serial") == SERIAL
                         and s.get("companion") == "ready", interval=0.3)
    note(f"companion ready ({secs:.1f} s)")
    test_activity(True)
    wait_until("test screen in the launcher", 5, test_activity_listed, interval=0.2)


def debug_steps_sent(window):
    """The UTC times of the `debug input` lines in a Window's log."""
    out = []
    for line in window.lines():
        if ": debug input" in line:
            out.append(datetime.fromisoformat(line.split()[0].replace("Z", "+00:00")).timestamp())
    return out


# --- Plan 8b: the agent's unlock, clipboard and notification tools (items 51-54) ------------

# s the suite waits for unlock_phone, read_clipboard and write_clipboard: lantern mcp's own limit
# for them is 8 + 80 + 5 s (a locked phone's call waits for Plan 7's unlock outcome).
UNLOCK_CALL_WAIT = 100
CLIP_PC_QUIET = 2.0  # item 51: s after an agent write that Klipper must still hold his text
SETTINGS_APPLY = 3.0  # item 51: s for a settings.toml edit to apply (as item 17)
DISMISS_WAIT = 600  # item 54: s it waits for his dismissal of the unlock notice (capped)
UNLOCK_LOG_GRACE = 3.0  # item 54: s for `unlock: ok in` to follow a read of unlocked
# Items 51-54's deadlines (s) for state they wait on.
FIELD_WAIT = 10  # 51: the test screen's editable field in read_tree
PASTE_WAIT = 10  # 51: the test screen logs the pasted text
LIST_WAIT = 10  # 52: list_notifications lists a posted test notification
FIRE_WAIT = 15  # 52: the opened notification's intent fires (its marker in logcat)
NOTIF_GONE_WAIT = 5  # 52: an opened notification is no longer listed
HELPER_LOG_WAIT = 5  # 53: the helper logs the agent's lock read
LOCK_CHANGE_WAIT = 15  # 54: deviceLocked follows KEYCODE_SLEEP / his unlock
NOTICE_WAIT = 10  # 54: Lantern's "Unlock your <phone>" Notify after unlock_phone
# Item 52 reads the phone's focused display again this long after an open settles (Task 4 P2: a
# late PendingIntent.send could move the phone's focus after the focus-back).
FOCUS_SETTLE = 3.0
TEST_IDS_52 = (520, 521)  # item 52's test notification ids
CLIP_TAG = "lantern-agent-"  # item 51's written texts start with this (never his text)
PASTE_KEY = 279  # KEYCODE_PASTE


def helper_lock_lines(since, serial=None):
    """The helper's `lock: …` lines since phone time `since`, in order."""
    return [m for _, m in logcat_since(since, ["lantern"], serial=serial) if m.startswith("lock: ")]


def agent_stretch_problems(msgs):
    """Ruling C2 over the helper's `lock: …` lines (in order): a stretch an agent's lock read
    opens sends `locked{reason: agent}` (`lock: phone locked (agent)`) before that read's
    `lock_state` (`lock: agent query: locked`). Returns what is wrong, in words: a read of
    locked with no open stretch before it, or an agent stretch whose read never followed it."""
    problems, open_, owed = [], False, False
    for m in msgs:
        if m.startswith("lock: phone locked ("):
            open_ = True
            owed = m == "lock: phone locked (agent)"
        elif m.startswith("lock: phone unlocked"):
            if owed:
                problems.append("a stretch opened by an agent read (`lock: phone locked "
                                "(agent)`) ended with no `lock: agent query: locked` after it")
            open_ = owed = False
        elif m.startswith("lock: agent query: "):
            if m == "lock: agent query: locked" and not open_:
                problems.append("`lock: agent query: locked` came with no `lock: phone locked "
                                "(…)` before it: the read's lock_state went before locked{agent}")
            owed = False
    if owed:
        problems.append("`lock: phone locked (agent)` with no `lock: agent query: locked` after "
                        "it")
    return problems


def phone_listed_locked(mcp, serial=None):
    """list_phones' `locked` for `serial` (default SERIAL): what an agent sees (`lantern status`
    has no lock field). Fails when the phone is not listed."""
    serial = serial or SERIAL
    phones = [p for p in tool_ok(mcp, "list_phones").get("phones", []) if p.get("serial") == serial]
    check(phones, f"list_phones does not list {serial}")
    return phones[0].get("locked")


def pc_clipboard():
    """Klipper's text (compared, never printed)."""
    text = klipper("getClipboardContents")
    return text[:-1] if text.endswith("\n") else text


def restorable(clip):
    """A read_clipboard answer the item can write back: plain text, not marked sensitive."""
    return clip.get("sensitive") is False and isinstance(clip.get("text"), str) \
        and clip["text"] != ""


def agent_open_notification(mcp, key, owed, item):
    """An agent's open_notification of `key` (one of the run's synthetic notifications of the
    companion) on SERIAL: (window id, reused). Owed as agent_open owes open_app's spawn: the
    companion's window ids before it (in memory) and a record without ids in the state file
    first, then the exact id it answered. The answer is open_app's (`win`, `reused`; P4)."""
    now = lanternd_pid()
    rec = {"key": f"{os.getpid()}-{time.monotonic_ns()}", "item": str(item), "serial": SERIAL,
           "pkg": COMPANION, "lanternd": int(now) if now.isdigit() else 0, "ids": []}
    entry = dict(rec, before=window_ids(mcp, COMPANION))
    update_agent_owed(lambda o: o["windows"].append(rec))
    owed.append(entry)
    before = lantern_open_pids(proc_cmdlines(), COMPANION)
    body = tool_ok(mcp, "open_notification", serial=SERIAL, key=key)
    check(body.get("op") == "opened", f"open_notification answered {body.get('op')!r}, want "
                                      "open_app's `opened`")
    win, reused = body["win"], body["reused"]
    if not reused:
        entry["ids"] = [win]
        set_record_ids(rec["key"], [win])
        for pid, argv in lantern_open_pids(proc_cmdlines(), COMPANION).items():
            if pid not in before:
                AGENT_PIDS[pid] = argv
    else:
        set_record_ids(rec["key"], [])
    note(f"open_notification: window {win}" + (" (reused)" if reused else ""))
    return win, reused


def synthetic_entry(mcp, title):
    """The one list_notifications entry whose title is `title` (compared in memory), or None;
    more than one ends the wait (Abort)."""
    found = [n for n in tool_ok(mcp, "list_notifications", serial=SERIAL).get("notifications", [])
             if n.get("title") == title]
    abort_if(len(found) > 1, f"list_notifications lists {len(found)} entries with the test "
                             "notification's title, want one")
    return found[0] if found else None


def notice_dismissed(mon, nid):
    """He dismissed notice `nid`: a NotificationClosed for it with reason 2 (dismissed by the
    user) and no ActionInvoked for it before (a close after his click on Enter PIN… or on the
    notice is the click's, not a dismissal)."""
    for s in mon.signals():
        if s["id"] != nid:
            continue
        if s["member"] == "ActionInvoked":
            return []
        if s["member"] == "NotificationClosed" and s.get("reason") == 2:
            return [s]
    return []


def notice_clicked(mon, nid):
    """The ActionInvoked signals for notice `nid` (a click on Enter PIN… or on the notice)."""
    return [s for s in mon.signals() if s["member"] == "ActionInvoked" and s["id"] == nid]


def notices_titled(mon, summary, since=0):
    """Lantern's Notify calls titled `summary` among the monitor's calls from index `since`."""
    return [c for c in mon.calls()[since:] if c["member"] == "Notify" and c["summary"] == summary]


# --- the items -----------------------------------------------------------------------------


class Suite:
    def __init__(self):
        self.settings = None

    def session_starts_on_plug(self):
        # Stop the daemon (reading the phone's own stay-awake value while no session runs), then
        # start it so the session start is observed from scratch.
        try:
            read_baseline(SERIAL)
        finally:
            with cleanup_block():
                systemctl("start", UNIT)
        adb("wait-for-device", timeout=60)
        st, secs = wait_ready(10)
        note(f"ready {secs:.1f} s after wait-for-device: {json.dumps(st)}")
        check(st["serial"] == SERIAL and st["helper"] and st["windows"] == [], f"status {st}")
        ph, _ = wait_until("phone armed", 5, lambda: armed(s := phone_state()) and s)
        note(f"phone during the session: {ph}")

    def open_settings_creates_one_display(self):
        self.settings = w = Window(SETTINGS, "settings")
        wait_until("opened", 15, lambda: w.find("opened"))
        _, opened = w.find("opened")[0]
        note(f"window log: opened {opened}")
        st = status()
        note(f"status: {json.dumps(st)}")
        check([x["pkg"] for x in st["windows"]] == [SETTINGS], f"status windows {st['windows']}")
        check(w.p.poll() is None, "window process exited")
        displays = lantern_displays()
        note(f"lantern displays: {displays}")
        check(len(displays) == 1, f"expected 1 lantern display, got {displays}")
        check(displays[0][0] == opened["phone_display"], "display id differs from opened")
        # The surface maps after the first decoded frame; give KWin a moment to list it.
        desc, _ = wait_until("KWin lists the window", 5,
                             lambda: (d := kwin_on(SETTINGS, DESCRIBE, "lantern_describe"))
                             and "count=1" in d[0] and d, interval=0.3)
        for line in desc:
            note(f"kwin: {line}")
        check("count=1" in desc[0], f"expected one KWin window: {desc}")
        # The window was opened without --phone: it resolved SERIAL and took its entry's name.
        want = app_id_of(SETTINGS)
        check(f"resourceClass={want} " in desc[1], f"app_id mismatch: want {want}: {desc[1]}")

    def second_open_focuses(self):
        second = Window(SETTINGS, "settings-second")
        code = second.wait_exit(10)
        second.kill()
        focused = [l for l in second.lines() if "already open" in l]
        note(f"second open exit={code}: {focused[-1].split(': ', 1)[-1] if focused else '-'}")
        check(code == 0 and focused, "second open did not focus the existing window")
        check(self.settings.p.poll() is None, "first window died")
        check(len(lantern_displays()) == 1, f"displays {lantern_displays()}")
        check(len(status()["windows"]) == 1, "status window count != 1")
        check(len(kwin_on(SETTINGS, FIND, "lantern_count")) and
              "count=1" in kwin_on(SETTINGS, FIND, "lantern_count")[0], "KWin window count != 1")

    def resize_to(self, width, height):
        """KWin-resizes the Settings window to width x height logical (client area) and waits
        for the helper's Resized equal to the window's own physical request. Returns
        (request, resized, seconds from the KWin call, seconds from the request)."""
        w = self.settings
        assert w is not None
        t0 = time.time()
        scales = []
        for line in kwin_on(SETTINGS, RESIZE, "lantern_resize", WIDTH=width, HEIGHT=height):
            note(f"kwin: {line}")
            scales += re.findall(r"scale=([0-9.]+)$", line)
        check(len(scales) == 1, f"KWin reported no output scale for the window: {scales}")

        def answered():
            reqs = w.find("resize", after=t0)
            if not reqs:
                return None
            want = reqs[-1][1]
            for ts, got in w.find("resized", after=t0):
                if (got["w"], got["h"]) == (want["w"], want["h"]):
                    return reqs[-1], (ts, got)
            return None
        try:
            ((rts, req), (ats, got)), _ = wait_until("Resized matching the request", 3, answered,
                                                     interval=0.05)
        except Fail:
            note(f"requests: {w.find('resize', after=t0)} answers: {w.find('resized', after=t0)}")
            raise
        note(f"window requested {req['w']}x{req['h']} dpi={req['dpi']} "
             f"(logical {width}x{height}, scale {int(req['w']) / width:.4g}); "
             f"helper Resized {got['w']}x{got['h']} {ats - t0:.3f} s after the KWin resize "
             f"({ats - rts:.3f} s after the window's request); KWin output scale {scales[0]}")
        return req, got, ats - t0, float(scales[0])

    def resize_reflows(self):
        # Step away first: the window may already be 900x900 (its size is remembered), and a
        # no-op resize sends nothing.
        self.resize_to(1000, 700)
        req, got, secs, scale = self.resize_to(RESIZE_LOGICAL, RESIZE_LOGICAL)
        want = round(RESIZE_LOGICAL * scale)
        check(int(req["w"]) == int(req["h"]) == want,
              f"request {req['w']}x{req['h']} is not {RESIZE_LOGICAL} x KWin scale {scale} = {want}")
        check(secs <= 1.0, f"Resized took {secs:.3f} s (> 1 s)")

    def close_quits(self):
        w = self.settings
        assert w is not None
        for line in kwin_on(SETTINGS, CLOSE, "lantern_close"):
            note(f"kwin: {line}")
        code = w.wait_exit(5)
        w.kill()
        closed = w.find("closed")
        note(f"window exit={code}, closed {closed[-1][1] if closed else '-'}")
        check(code == 0, f"window exit {code}")
        _, secs = wait_until("lantern display gone", 5, lambda: not lantern_displays())
        try:
            _, tsecs = wait_until("settings task gone from other displays", 5,
                                  lambda: not tasks_off_display0(SETTINGS))
        except Fail as e:
            raise Fail(f"{e}: {tasks_off_display0(SETTINGS)}")
        note(f"lantern displays: [] after {secs:.1f} s; no settings task off display 0 after "
             f"{tsecs:.1f} s")
        check(status()["windows"] == [], "status still lists a window")

    def app_exit_closes_window(self):
        w = Window(JELLY, "jelly", debug_input="key:Escape;key:Escape")
        try:
            wait_until("jelly opened", 15, lambda: w.find("opened"))
            note(f"opened {w.find('opened')[0][1]}")
            code = w.wait_exit(15)
        finally:
            with cleanup_block():
                w.kill()
        steps = [l for l in w.lines() if ": debug input" in l]
        closed = w.find("closed")
        note(f"debug input steps sent: {len(steps)}; closed {closed[-1][1] if closed else '-'}; "
             f"window exit={code}")
        check(code == 0, f"window exit {code}")
        check(closed and closed[-1][1].get("reason") == "AppExited", "not closed by app exit")
        wait_until("lantern display gone", 5, lambda: not lantern_displays())
        wait_until("jelly task gone from other displays", 5, lambda: not tasks_off_display0(JELLY))

    def daemon_kill_restores_phone(self):
        stay_on_baseline()  # before the kill: reading it later would stop/start lanternd
        if KILL_SIGNAL == "KILL":
            return self.daemon_sigkill_recovers()
        try:
            systemctl("kill", UNIT)
            st, secs = wait_until("phone restored", 5,
                                  lambda: restored(s := phone_state()) and s, interval=0.2)
            note(f"restored {secs:.1f} s after kill: {st}")
            active = systemctl("is-active", UNIT, check_rc=False).strip()
            note(f"{UNIT} after kill: {active}; starting it again")
        finally:
            with cleanup_block():
                systemctl("start", UNIT)
        st, secs = wait_ready(15)
        note(f"ready again after {secs:.1f} s")

    def daemon_sigkill_recovers(self):
        """SIGKILL: the daemon cannot clean up. The helper and its guard still exit and restore
        the phone, systemd restarts the daemon (Restart=on-failure), and the new session start
        removes the dead daemon's adb forward."""
        before = phone_state()
        check(armed(before), f"phone not armed before the kill: {before}")
        old_fwd, old_pids = before["forwards"], set(before["helper_pids"])
        since = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
        seen_restored = []
        try:
            systemctl("kill", "-s", "KILL", UNIT)

            def recovered():
                st = phone_state()
                if restored(st):
                    seen_restored.append(st)
                return (armed(st) and old_pids.isdisjoint(st["helper_pids"])
                        and st["forwards"] != old_fwd and st)
            st, secs = wait_until("new session armed without the old forward", 15, recovered,
                                  interval=0.2)
        finally:
            with cleanup_block():
                if systemctl("is-active", UNIT, check_rc=False).strip() != "active":
                    systemctl("start", UNIT)
        note(f"before: forwards={old_fwd} helper_pids={sorted(old_pids)}")
        note(f"after {secs:.1f} s: {st}")
        note(f"restored state observed between the sessions: {'yes' if seen_restored else 'no'}")
        removed = [ANSI.sub("", l).split(": ", 1)[-1] for l in
                   sh("journalctl", "--user", "-u", UNIT, "--since", since, "--no-pager",
                      "-o", "cat").splitlines() if "stale lantern forward" in l]
        note(f"daemon log: {removed}")
        check(len(st["forwards"]) == 1 and st["forwards"][0] not in old_fwd,
              f"stale forward kept: {st['forwards']}")
        rst, rsecs = wait_ready(15)
        check(rst["serial"] == SERIAL, f"status {rst}")
        note(f"lanternd restarted by systemd; ready: {json.dumps(rst)}")

    def usb_yank(self):
        """Unplug mid-session: the phone's own Cleanup turns the panel back on and restores
        stay-awake. Runs with `screen_off = true` in settings.toml (saved, set, lanternd
        restarted so the session applies it; the file is restored and lanternd restarted in a
        guarded cleanup), so the panel really is off before the yank and the restore path that
        turns it on is the one tested. The restore is read from the helper's logcat since the
        yank (Android's own screen timeout may sleep the phone again before anyone looks)."""
        base_stay_on = stay_on_baseline()
        path = settings_file()
        saved_file = path.read_bytes() if path.exists() else None
        note(f"{path}: " + (f"saved ({len(saved_file)} bytes)" if saved_file is not None
                            else "absent"))

        def restore_file():
            if saved_file is None:
                path.unlink(missing_ok=True)
                note(f"removed {path} (it was absent)")
            else:
                path.write_bytes(saved_file)
                note(f"restored {path}")

        def restart_ready():
            systemctl("restart", UNIT)
            _, secs = wait_ready(15)
            note(f"lanternd restarted with the saved settings; ready {secs:.1f} s after")

        ok = False
        try:
            edit_settings(saved_file, "screen_off", "true")
            systemctl("restart", UNIT)
            _, secs = wait_ready(15)
            panel, psecs = wait_until("panel Off with screen_off = true", 10,
                                      lambda: (p := phone_state()["panel"]) == "Off" and p,
                                      interval=0.3)
            note(f"screen_off = true: ready {secs:.1f} s after the restart, panel {panel} "
                 f"{psecs:.1f} s after")
            before = status()
            pids = phone_state()["helper_pids"]
            check(before["state"] == "ready", f"not ready before the yank: {before}")
            t0 = phone_now()
            ask(f"Pull {SERIAL}'s USB cable now, keep it out at least 15 s, then plug it back "
                f"in (waiting up to {MANUAL_WAIT} s per step).")
            wait_off_and_back()
            lines = [m for _, m in logcat_since(t0, ["lantern"])]
            restores = [l for l in lines if "restored" in l]
            note(f"helper log: {restores[-1].strip() if restores else '(no restore line)'}")
            check(any("cleanup: panel on" in l for l in lines),
                  "no 'cleanup: panel on' in the helper log since the yank")
            note("helper log since the yank: cleanup: panel on")
            st, secs = wait_ready(15)
            new = phone_state()["helper_pids"]
            note(f"fresh session {secs:.1f} s after replug; helper pids {pids} -> {new}")
            check(set(new).isdisjoint(pids), "helper process was not replaced")
            check(any("stay_on_while_plugged_in to " + base_stay_on in l for l in restores),
                  "no stay-awake restore logged")
            ok = True
        finally:
            with cleanup_block():
                # The phone back first (a failure mid-yank may find it still unplugged), then the
                # settings file, then a session with Sahaj's own settings.
                cleanup(ok, ("the phone back on adb", wait_back_on_adb),
                        ("restore settings.toml", restore_file),
                        ("restart lanternd with the saved settings", restart_ready))

    # --- Plan 2 ----------------------------------------------------------------------------

    def companion_linked(self):
        """A fresh session links the companion: `lantern status` shows companion ready within
        10 s of the session being ready."""
        systemctl("restart", UNIT)
        st, secs = wait_ready(15)
        note(f"ready {secs:.1f} s after the restart: companion={st.get('companion')}")
        st, csecs = wait_until("companion ready", 10,
                               lambda: (s := status()).get("companion") == "ready" and s)
        note(f"companion ready {csecs:.1f} s after ready: {json.dumps(st)}")
        ph = phone_state()
        note(f"phone keyboard during the session: ime={ph['ime']} imes={ph['imes']}")

    def catalogue_tracks_phone(self):
        found = entry_for(SERIAL, SETTINGS)
        check(found is not None, f"no menu entry of {SETTINGS} for {SERIAL} in {applications_dir()}")
        assert found is not None
        path, settings = found
        icon = Path(settings.get("Icon", ""))
        note(f"{path.name}: Name={settings.get('Name')} Icon={icon} "
             f"Exec={settings.get('Exec')}")
        check(settings.get("Name") == "Settings", f"Name={settings.get('Name')!r}")
        check(icon.is_absolute() and icon.is_file()
              and icon.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"Icon {icon} is not a PNG")
        def comp():
            return entry_for(SERIAL, COMPANION)
        if comp() is not None or test_activity_listed():
            note("test screen left enabled by an earlier run; disabling it first")
            test_activity(False)
            wait_until("companion entry gone before the test", 10,
                       lambda: comp() is None, interval=0.2)
        try:
            test_activity(True)
            (path, entry), secs = wait_until("companion entry appears", 5, comp, interval=0.1)
            note(f"TEST_ACTIVITY on: {path.name} appeared after {secs:.1f} s "
                 f"(Name={entry.get('Name')})")
            test_activity(False)
            _, secs = wait_until("companion entry removed", 5,
                                 lambda: comp() is None, interval=0.1)
            note(f"TEST_ACTIVITY off: {path.name} removed after {secs:.1f} s")
        finally:
            with cleanup_block():
                test_activity(False)

    def title_is_label(self):
        w = Window(SETTINGS, "settings-title")
        try:
            wait_until("opened", 15, lambda: w.find("opened"))
            desc, _ = wait_until("KWin lists the window", 5,
                                 lambda: (d := kwin_on(SETTINGS, DESCRIBE, "lantern_describe"))
                                 and "count=1" in d[0] and d, interval=0.3)
            for line in desc:
                note(f"kwin: {line}")
            m = re.search(r" caption=(.*) client=", desc[1])
            check(m and m.group(1) == "Settings", f"caption {m.group(1) if m else desc[1]!r}")
            sizes = windows_json()
            before = sizes.stat().st_mtime_ns if sizes.exists() else None
            kwin_on(SETTINGS, CLOSE, "lantern_close")
            code = w.wait_exit(5)
            check(code == 0, f"window exit {code}")
            # The size is remembered under SERIAL's key (the window resolved SERIAL).
            key = size_key_of(SETTINGS)
            after = sizes.stat().st_mtime_ns if sizes.exists() else None
            check(after is not None and after != before, f"{sizes} was not written on close")
            keys = json.loads(sizes.read_text())
            check(key in keys, f"{sizes} has no key {key!r}: {sorted(keys)}")
            note(f"windows.json[{key!r}] = {keys[key]}")
        finally:
            with cleanup_block():
                w.kill()
        wait_until("lantern display gone", 5, lambda: not lantern_displays())

    def _test_window(self, tag, steps, timeout):
        """Opens the companion's test screen with debug steps (ending in `close`), waits for the
        window to exit, and returns (window, phone time before the open)."""
        test_activity(True)
        wait_until("test screen in the launcher", 5, test_activity_listed, interval=0.2)
        since = phone_now()
        w = Window(COMPANION, tag, debug_input=("focus;" if NESTED else "") + steps)
        try:
            wait_until("test screen opened", 15, lambda: w.find("opened"))
            note(f"opened {w.find('opened')[0][1]}")
            code = w.wait_exit(timeout)
        finally:
            with cleanup_block():
                w.kill()
        closed = w.find("closed")
        note(f"window exit={code}, closed {closed[-1][1] if closed else '-'}")
        check(code == 0, f"window exit {code}")
        return w, since

    def ime_unicode_text(self):
        ok = False
        try:
            ime = phone_state()["ime"]
            note(f"default_input_method during the session: {ime}")
            check(ime == LANTERN_IME, f"the Lantern keyboard is not selected: {ime}")
            _, since = self._test_window(
                "ime-text", "tap:0.5,0.15;text:Tiếng Việt 👍;compose:việ;finish;close", 40)
            texts = [m for _, m in logcat_since(since, ["LanternTest"])]
            for t in texts:
                note(f"LanternTest: {t}")
            check(texts and texts[-1] == f"text={IME_TEXT}",
                  f"last LanternTest line {texts[-1] if texts else None!r}, want 'text={IME_TEXT}'")
            ops = [m for _, m in logcat_since(since, ["LanternCompanion"]) if "ime op=" in m]
            note(f"companion: {ops}")
            leaked = [m for _, m in logcat_since(since, ["LanternCompanion", "lantern"])
                      if "Tiếng" in m or "việ" in m]
            check(not leaked, f"typed text in the companion/helper log: {leaked}")
            ok = True
        finally:
            with cleanup_block():
                cleanup(ok, ("disable the test screen", lambda: test_activity(False)))

    def clipboard_both_ways(self):
        saved = klipper("getClipboardContents")
        saved = saved[:-1] if saved.endswith("\n") else saved
        note(f"saved the PC clipboard text ({len(saved)} chars)")
        tag = f"{os.getpid()}{int(time.time()) % 100000}"
        pc_text, phone_text = f"lantern-pc-{tag}", f"from-phone-{tag}"
        ok = False
        try:
            # 1. PC -> phone, before the window opens (the helper logs the length only).
            since = phone_now()
            klipper("setClipboardContents", pc_text)
            want = f"clip: PC clipboard ({len(pc_text)} chars) set on the phone"
            _, secs = wait_until("PC clipboard set on the phone", 5, lambda: [
                m for _, m in logcat_since(since, ["lantern"]) if m == want], interval=0.3)
            note(f"helper: {want!r} within {secs:.1f} s")
            # 2. Paste it into the test screen; 3. copy a phone text back to the PC.
            test_activity(True)
            wait_until("test screen in the launcher", 5, test_activity_listed, interval=0.2)
            since = phone_now()
            w = Window(COMPANION, "clipboard", debug_input=("focus;" if NESTED else "") +
                       f"tap:0.5,0.15;key:Ctrl+V;key:Ctrl+A;text:{phone_text};key:Ctrl+A;"
                       f"key:Ctrl+C;close")
            try:
                wait_until("test screen opened", 15, lambda: w.find("opened"))
                _, _ = wait_until("Klipper holds the phone's copy", 40,
                                  lambda: klipper("getClipboardContents").rstrip("\n")
                                  == phone_text, interval=0.05)
                got_at = time.time()
                code = w.wait_exit(15)
            finally:
                with cleanup_block():
                    w.kill()
            check(code == 0, f"window exit {code}")
            ctrl_c = [datetime.fromisoformat(l.split()[0].replace("Z", "+00:00")).timestamp()
                      for l in w.lines() if "debug input" in l and "Key(KeyC, true)" in l]
            check(ctrl_c, "no Ctrl+C debug step in the window log")
            lag = got_at - ctrl_c[-1]
            note(f"phone -> PC: Klipper held {phone_text!r} {lag:.3f} s after the Ctrl+C step")
            check(lag <= 2.0, f"phone copy reached Klipper after {lag:.3f} s (> 2 s)")
            texts = [m for _, m in logcat_since(since, ["LanternTest"])]
            for t in texts:
                note(f"LanternTest: {t}")
            check(f"text={pc_text}" in texts, f"Ctrl+V did not paste {pc_text!r}")
            helper = [m for _, m in logcat_since(since, ["lantern"]) if m.startswith("clip:")]
            note(f"helper: {helper}")
            check(helper.count(f"clip: phone copy ({len(phone_text)} chars) sent to the PC") == 1,
                  "phone copy not sent exactly once")
            ok = True
        finally:
            with cleanup_block():
                # The user's clipboard first: disabling the test screen fails exactly when the phone
                # dropped, and the suite's own finally disables it again anyway.
                def restore():
                    klipper("setClipboardContents", saved)
                    note("restored the PC clipboard text")
                cleanup(ok, ("restore the PC clipboard", restore),
                        ("disable the test screen", lambda: test_activity(False)))

    def usb_yank_restores_keyboard(self):
        """Unplug: the phone's own cleanup puts the keyboard back. lanternd is stopped once it
        is idle (the phone gone), so no new session switches the keyboard again before the
        check after the replug."""
        base = baseline()
        st = status()
        check(st["state"] == "ready", f"not ready before the yank: {st}")
        check(phone_state()["ime"] == LANTERN_IME, "the Lantern keyboard is not selected")
        t0 = phone_now()
        ask(f"Pull {SERIAL}'s USB cable now, keep it out at least 15 s, then plug it back in "
            f"(waiting up to {MANUAL_WAIT} s per step).")
        ok = False
        try:
            _, secs = wait_until(f"{SERIAL} off adb (cable pulled)", MANUAL_WAIT,
                                 lambda: adb_state() != "device", interval=0.2)
            note(f"phone off adb after {secs:.1f} s")
            secs = wait_idle_unplugged()
            systemctl("stop", UNIT)
            note(f"lanternd idle {secs:.1f} s later; stopped it")
            wait_back_on_adb()
            ph = phone_state()
            note(f"after replug, lanternd stopped: {ph}")
            lines = [m for _, m in logcat_since(t0, ["lantern", "LanternCompanion"])
                     if "ime_restored" in m or "default_input_method" in m]
            for l in lines:
                note(f"logcat: {l}")
            check(any("ime_restored" in l or f"default_input_method to {base['ime']}" in l
                      for l in lines), "no keyboard restore logged while unplugged")
            check(ph["ime"] == base["ime"] and ph["imes"] == base["imes"],
                  f"keyboard not restored: {ph['ime']} / {ph['imes']}, want {base}")
            check(ph["stay_on"] == base["stay_on"], f"stay_on {ph['stay_on']}")
            ok = True
        finally:
            with cleanup_block():
                # The phone back first, then lanternd serving it again.
                def start_ready():
                    if systemctl("is-active", UNIT, check_rc=False).strip() != "active":
                        systemctl("start", UNIT)
                    wait_ready(15)
                cleanup(ok, ("the phone back on adb", wait_back_on_adb),
                        ("lanternd ready", start_ready))

    # --- Plan 3 ----------------------------------------------------------------------------

    def phones_keep_their_entries(self):
        """Another phone's per-phone menu entry survives this phone's full sync byte for byte,
        and this phone's own entry names it with --phone."""
        # The format of catalog::desktop_file for a non-primary phone "lantern-test-other":
        # lantern.dev.lantern.test.other-plantern_test_other.desktop.
        name, text = per_phone_entry("dev.lantern.test.other", "lantern-test-other",
                                     "Lantern test other")
        other = applications_dir() / name
        check(not other.exists(), f"{other} exists before the test")
        planted = text.encode()
        ok = False
        try:
            other.parent.mkdir(parents=True, exist_ok=True)
            other.write_bytes(planted)
            systemctl("restart", UNIT)
            _, secs = wait_ready(15)
            _, csecs = wait_until("companion ready", 10,
                                  lambda: status().get("companion") == "ready")
            note(f"ready {secs:.1f} s, companion ready {csecs:.1f} s after; "
                 "waiting 10 s for the full sync")
            time.sleep(10)
            check(other.exists(), f"{other.name} was deleted by {SERIAL}'s full sync")
            check(other.read_bytes() == planted, f"{other.name} was rewritten")
            note(f"{other.name} unchanged")
            found = entry_for(SERIAL, SETTINGS)
            check(found is not None, f"no menu entry of {SETTINGS} for {SERIAL}")
            assert found is not None
            path, settings = found
            note(f"{path.name}: X-Lantern-Serial={settings.get('X-Lantern-Serial')} "
                 f"Exec={settings.get('Exec')}")
            check(f"--phone {SERIAL} " in settings.get("Exec", ""),
                  f"Exec={settings.get('Exec')!r} lacks --phone {SERIAL}")
            ok = True
        finally:
            with cleanup_block():
                cleanup(ok, ("remove the planted entry", lambda: other.unlink(missing_ok=True)))

    def not_on_this_phone_notice(self):
        """After this phone's full sync, opening an app only another phone has is refused
        (exit 1) with "Connect your <that phone's name>", and this phone's device record has
        its name. The window resolves the other phone (it has the app; the live one lacks it) and
        logs that line both when lanternd offers to connect it and on the window's own
        fallback notice."""
        pkg = "dev.lantern.test.absent"
        name, planted = per_phone_entry(pkg, "lantern-test-other", "Lantern test absent")
        entry = applications_dir() / name
        record = devices_dir() / "lantern-test-other.json"
        check(not entry.exists(), f"{entry} exists before the test")
        check(not record.exists(), f"{record} exists before the test")
        ok = False
        try:
            entry.parent.mkdir(parents=True, exist_ok=True)
            entry.write_text(planted)
            record.parent.mkdir(parents=True, exist_ok=True)
            record.write_text(json.dumps({"companion": True, "since": 0, "name": "Test Phone"}))
            wait_ready(15)
            _, csecs = wait_until("companion ready", 10,
                                  lambda: status().get("companion") == "ready")
            note(f"companion ready after {csecs:.1f} s; waiting 10 s for the full sync")
            time.sleep(10)
            t0 = time.monotonic()
            w = Window(pkg, "not_on_this_phone")
            code = w.wait_exit(5)
            secs = time.monotonic() - t0
            lines = w.lines()
            for line in lines:
                if "connect notice" in line or "not on this phone" in line:
                    note(f"stderr: {line.strip()}")
            check(code == 1, f"lantern open {pkg} -> {code}, want 1 ({w.log})")
            check(any("connect notice: Connect your Test Phone" in l for l in lines),
                  f"no 'connect notice: Connect your Test Phone' in {w.log}")
            note(f"refused in {secs:.1f} s")
            mine = devices_dir() / f"{SERIAL}.json"
            check(mine.exists(), f"{mine} is missing")
            name = json.loads(mine.read_text()).get("name")
            check(isinstance(name, str) and name.strip(), f"{mine.name} has no name: {name!r}")
            note(f"{mine.name}: name={name!r}")
            ok = True
        finally:
            with cleanup_block():
                cleanup(ok, ("remove the planted entry", lambda: entry.unlink(missing_ok=True)),
                        ("remove the planted device record",
                         lambda: record.unlink(missing_ok=True)))

    def keyboard_setting_off(self):
        """`lantern_keyboard = false` gives a stay-awake-only session at the next connection:
        the phone's keyboard settings stay its own, the companion is still ready. Back on, the
        Lantern keyboard is selected again; and with lanternd stopped (item 7's path) all three
        settings are the originals."""
        base = baseline()  # the originals, read with lanternd stopped
        note(f"originals: default_input_method={base['ime']} "
             f"enabled_input_methods={base['imes']} stay_on_while_plugged_in={base['stay_on']}")
        path = settings_file()
        saved_file = path.read_bytes() if path.exists() else None
        note(f"{path}: " + (f"saved ({len(saved_file)} bytes)" if saved_file is not None
                            else "absent"))

        def restore_file():
            if saved_file is None:
                path.unlink(missing_ok=True)
                note(f"removed {path} (it was absent)")
            else:
                path.write_bytes(saved_file)
                note(f"restored {path}")

        def restart_ready(what):
            systemctl("restart", UNIT)
            _, secs = wait_ready(15)
            st, csecs = wait_until("companion ready", 10,
                                   lambda: (s := status()).get("companion") == "ready" and s)
            note(f"{what}: ready {secs:.1f} s after the restart, companion ready {csecs:.1f} s "
                 f"after: {json.dumps(st)}")

        ok = False
        try:
            # 2. Every other line kept; lantern_keyboard replaced.
            old = saved_file.decode("utf-8", "replace") if saved_file is not None else ""
            lines = [l for l in old.splitlines()
                     if not l.strip().startswith("lantern_keyboard")]
            path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
            path.write_text("\n".join(lines + ["lantern_keyboard = false"]) + "\n")
            since = phone_now()
            restart_ready("keyboard off")
            # 3. The phone's keyboard is untouched; only stay-awake is Lantern's.
            ph = phone_state()
            note(f"during the session: ime={ph['ime']} imes={ph['imes']} stay_on={ph['stay_on']}")
            check(ph["ime"] == base["ime"], f"default_input_method {ph['ime']}, want {base['ime']}")
            check(ph["imes"] == base["imes"],
                  f"enabled_input_methods {ph['imes']}, want {base['imes']}")
            check(ph["stay_on"] == STAY_ON_SESSION, f"stay_on {ph['stay_on']}")
            off, _ = wait_until("'keyboard off in Lantern settings' in logcat", 5, lambda: [
                m for _, m in logcat_since(since, ["lantern"])
                if "keyboard off in Lantern settings" in m], interval=0.3)
            note(f"helper: {off[-1]}")
            # 4. Back on: the next session selects the Lantern keyboard again.
            restore_file()
            restart_ready("keyboard back on")
            ime, secs = wait_until("the Lantern keyboard selected", 10,
                                   lambda: (i := phone_state()["ime"]) == LANTERN_IME and i,
                                   interval=0.3)
            note(f"default_input_method {ime} {secs:.1f} s after ready")
            ok = True
        finally:
            with cleanup_block():
                # The settings file first, then 5. the phone's settings with lanternd stopped.
                cleanup(ok, ("restore settings.toml", restore_file),
                        ("phone settings are the originals with lanternd stopped",
                         lambda: self._keyboard_originals_after_stop(base)))

    def _keyboard_originals_after_stop(self, base):
        """Stops lanternd as item 7 does (`systemctl kill`, wait for the phone to be released),
        checks the three settings equal `base`, restores any that don't by hand (and fails),
        then starts lanternd again."""
        keys = [("secure", "default_input_method", "ime"),
                ("secure", "enabled_input_methods", "imes"),
                ("global", "stay_on_while_plugged_in", "stay_on")]
        try:
            systemctl("kill", UNIT)
            st, secs = wait_until("phone released after kill", 10,
                                  lambda: released(s := phone_state()) and not s["journal"] and s,
                                  interval=0.2)
            note(f"released {secs:.1f} s after kill: ime={st['ime']} imes={st['imes']} "
                 f"stay_on={st['stay_on']}")
            wrong = [(ns, key, st[f], base[f]) for ns, key, f in keys if st[f] != base[f]]
            for ns, key, got, want in wrong:
                if want in (None, "null"):
                    adb("shell", f"settings delete {ns} {key}")
                else:
                    adb("shell", f"settings put {ns} {key} {shlex.quote(want)}")
                note(f"restored {ns}/{key} by hand: {got} -> {want}")
            check(not wrong, "not the originals with lanternd stopped: " +
                  ", ".join(f"{key}={got} (want {want})" for _, key, got, want in wrong))
        finally:
            with cleanup_block():
                if systemctl("is-active", UNIT, check_rc=False).strip() != "active":
                    systemctl("start", UNIT)
        _, secs = wait_ready(15)
        note(f"ready again after {secs:.1f} s")

    def clipboard_setting_off(self):
        """A hand edit `clipboard_sync = false` in settings.toml applies live (within 2 s): a
        phone copy made through the test screen never reaches Klipper."""
        path = settings_file()
        saved_file = path.read_bytes() if path.exists() else None
        note(f"{path}: " + (f"saved ({len(saved_file)} bytes)" if saved_file is not None
                            else "absent"))
        saved = klipper("getClipboardContents")
        saved = saved[:-1] if saved.endswith("\n") else saved
        note(f"saved the PC clipboard text ({len(saved)} chars)")
        phone_text = f"phone-off-{os.getpid()}{int(time.time()) % 100000}"
        ok = False
        try:
            # 2. Every other line kept; clipboard_sync replaced.
            old = saved_file.decode("utf-8", "replace") if saved_file is not None else ""
            lines = [l for l in old.splitlines()
                     if not l.strip().startswith("clipboard_sync")]
            path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
            path.write_text("\n".join(lines + ["clipboard_sync = false"]) + "\n")
            time.sleep(3)
            # 3. A phone copy through the test screen (item 13's path).
            test_activity(True)
            wait_until("test screen in the launcher", 5, test_activity_listed, interval=0.2)
            since = phone_now()
            w = Window(COMPANION, "clipboard_off", debug_input=("focus;" if NESTED else "") +
                       f"tap:0.5,0.15;key:Ctrl+A;text:{phone_text};key:Ctrl+A;key:Ctrl+C;close")
            try:
                wait_until("test screen opened", 15, lambda: w.find("opened"))
                code = w.wait_exit(15)
            finally:
                with cleanup_block():
                    w.kill()
            check(code == 0, f"window exit {code}")
            deadline = time.monotonic() + 3
            while time.monotonic() < deadline:
                check(klipper("getClipboardContents").rstrip("\n") != phone_text,
                      "Klipper got the phone's copy with clipboard_sync = false")
                time.sleep(0.1)
            note("Klipper did not get the phone's copy within 3 s")
            texts = [m for _, m in logcat_since(since, ["LanternTest"])]
            check(f"text={phone_text}" in texts, f"the test screen never held {phone_text!r}")
            # The helper cannot know the PC's setting (no message tells it), so it still sends
            # the copy over the link and lanternd drops it; its line is recorded, not checked.
            helper = [m for _, m in logcat_since(since, ["lantern"]) if m.startswith("clip:")]
            note(f"helper: {helper}")
            ok = True
        finally:
            with cleanup_block():
                # The settings file first (so sync is back on), then the user's clipboard text,
                # then the test screen; each guarded on its own.
                def restore_file():
                    if saved_file is None:
                        path.unlink(missing_ok=True)
                        note(f"removed {path} (it was absent)")
                    else:
                        path.write_bytes(saved_file)
                        note(f"restored {path}")

                def restore_clipboard():
                    klipper("setClipboardContents", saved)
                    note("restored the PC clipboard text")
                cleanup(ok, ("restore settings.toml", restore_file),
                        ("restore the PC clipboard", restore_clipboard),
                        ("disable the test screen", lambda: test_activity(False)))


    def disconnect_and_connect(self):
        """`lantern disconnect SERIAL` ends the session and the helper restores the phone within
        5 s; lanternd then stays `paused` with the phone `off` (in `status.phones` and its
        record) and no restart for 15 s. `lantern connect SERIAL` makes it ready again within
        15 s and clears `off`."""
        base = baseline()  # 1. the originals, read with lanternd stopped
        note(f"originals: stay_on={base['stay_on']} ime={base['ime']} imes={base['imes']}")
        connected = False
        try:
            # 2. Disconnect: restored, and paused (off) for 15 s.
            note(f"lantern disconnect {SERIAL}: {lantern_cmd('disconnect', SERIAL)}")
            st, secs = wait_until("phone restored", 5,
                                  lambda: restored(s := phone_state()) and s, interval=0.2)
            note(f"restored {secs:.1f} s after disconnect: {st}")
            check(device_record().get("off") is True,
                  f"record not off after disconnect: {device_record()}")
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline:
                now = status()
                check(now["state"] == "paused" and now["serial"] == SERIAL,
                      f"not paused after disconnect: {json.dumps(now)}")
                check(phone_status(SERIAL).get("state") == "off",
                      f"phone not off after disconnect: {json.dumps(now)}")
                check(not phone_state()["helper_pids"], "a helper started while paused")
                time.sleep(1)
            note(f"paused for 15 s: {json.dumps(status())}")
            # 3. Connect: ready again, off cleared.
            note(f"lantern connect {SERIAL}: {lantern_cmd('connect', SERIAL)}")
            _, secs = wait_ready(15)
            connected = True
            note(f"ready {secs:.1f} s after connect")
            check("off" not in phone_status(SERIAL),
                  f"status still says off: {json.dumps(phone_status(SERIAL))}")
            check(device_record().get("off") is not True,
                  f"record still off after connect: {device_record()}")
        finally:
            with cleanup_block():
                # 4. Leave lanternd ready, whatever failed.
                if not connected:
                    cleanup(False, ("lantern connect", lambda: lantern_connect_when_up()),
                            ("lanternd ready", lambda: wait_ready(15)))


    def tray_menu(self):
        """The tray (real session bus, desktop unlocked): lanternd's StatusNotifierItem is
        registered with the watcher, its menu has a checked row named after the phone (id
        100n), its "Remember <phone>'s PIN" checkmark row (100n+3; its state is noted, it is
        not clicked: item 43 covers what it does), `Quit Lantern` (11) and the Autoconnect row
        (14). Clicking the phone row switches
        it off (state `off`) and restores the phone within 5 s and unchecks the row; clicking
        it again makes it ready within 15 s. Opening the menu by hand stays a manual check; a
        screenshot is saved for it."""
        # baseline() restarts lanternd, which gives the tray a new bus name: take it first.
        base = baseline()
        note(f"originals: stay_on={base['stay_on']} ime={base['ime']} imes={base['imes']}")
        wait_ready(15)
        name = tray_name()

        def registered():
            out = sh("busctl", "--user", "--json=short", "get-property",
                     "org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher",
                     "org.kde.StatusNotifierWatcher", "RegisteredStatusNotifierItems")
            return [i for i in json.loads(out)["data"] if i.startswith(name)]
        items, secs = wait_until("lantern's tray item registered", 10, registered)
        note(f"registered {items} ({secs:.1f} s)")

        def rows():
            return tray_rows(name)

        def click(cid):
            tray_click(name, cid)

        device = adb("shell", "settings get global device_name").strip()
        (row, menu), _ = wait_until(f"a checkmark row {device!r}", 15,
                                    lambda: tray_phone_row(name, device))
        note(f"menu: {menu}; the phone's row is {row}")
        check(menu[row][1] == 1, f"row {row} is not checked: {menu[row]}")
        check(menu.get(11, ("",))[0] == "Quit Lantern", f"no Quit Lantern row: {menu}")
        check(14 in menu, f"no Autoconnect row (14): {menu}")
        remember = remember_row(menu, row, device)
        check(remember is not None,
              f"no \"Remember {device}'s PIN\" checkmark row ({row + 3}): {menu}")
        note(f"row {remember[0]} \"Remember {device}'s PIN\" is "
             f"{'on' if remember[1] == 1 else 'off'} (not clicked)")
        connected = False
        try:
            click(row)
            st, secs = wait_until("off after the tray click", 5,
                                  lambda: (p := phone_status(SERIAL)).get("state") == "off"
                                  and p)
            note(f"off {secs:.1f} s after the click: {json.dumps(st)}")
            st, secs = wait_until("phone restored", 5,
                                  lambda: restored(s := phone_state()) and s, interval=0.2)
            note(f"restored {secs:.1f} s later")
            wait_until(f"row {row} unchecked", 5,
                       lambda: rows().get(row, ("", None))[1] == 0)
            click(row)
            _, secs = wait_ready(15)
            connected = True
            note(f"ready {secs:.1f} s after the tray's second click")
        finally:
            with cleanup_block():
                if not connected:
                    cleanup(False, ("lantern connect", lambda: lantern_connect_when_up()),
                            ("lanternd ready", lambda: wait_ready(15)))
        shot = LOG_DIR / "tray.png"
        r = subprocess.run(["spectacle", "-b", "-n", "-o", str(shot)], capture_output=True,
                           text=True, timeout=30)
        note(f"screenshot for the report: {shot}" if r.returncode == 0 and shot.exists()
             else f"no screenshot (spectacle -> {r.returncode}: {r.stderr.strip()})")


    def unlock_prompt(self):
        """Manual, PIN-locked phone (Motorola ZD222LMDFV: run with LANTERN_SERIAL=ZD222LMDFV and
        lanternd serving it). Sahaj types the PIN into the real KDE dialog; this item never sees
        or prints it. Locks the phone, copies a tag on the PC and expects "Unlock your <name>"
        (a Notify on the session bus) within 3 s; after Sahaj submits the right PIN the phone
        unlocks within 5 s, the tag is on the phone's clipboard (pasted into the test screen)
        and the panel is back as the session left it (off only with `screen_off = true`). Then a
        wrong-PIN pass: "That PIN didn't unlock", exactly one `unlock: still locked` in the helper
        log, the panel as the session left it, and Sahaj unlocks through
        "Try again". The PC clipboard and the test screen are restored afterwards."""
        check(SERIAL == "ZD222LMDFV",
              f"item 21 needs the PIN-locked Motorola: LANTERN_SERIAL=ZD222LMDFV (got {SERIAL}), "
              "and `systemctl --user set-environment LANTERN_SERIAL=ZD222LMDFV` + restart lanternd")
        wait_ready(15)
        st = status()
        check(st.get("serial") == SERIAL, f"lanternd serves {st.get('serial')}, not {SERIAL}")
        name = adb("shell", "settings", "get", "global", "device_name").strip() or SERIAL
        note(f"phone name: {name}")

        def locked():
            return device_locked()

        def lock():
            adb("shell", "input", "keyevent", "KEYCODE_SLEEP")
            _, secs = wait_until("deviceLocked=1", 15, lambda: locked() is True, interval=0.3)
            note(f"phone locked {secs:.1f} s after KEYCODE_SLEEP")

        # Lantern's Notify calls on the real session bus (NotifyMonitor keeps no other app's).
        # Only matched summaries are ever printed.
        monitor = NotifyMonitor("21").__enter__()

        def summaries():
            return [c["summary"] for c in monitor.calls() if c["member"] == "Notify"
                    and re.match(r"(Unlock your|That PIN didn't unlock|Couldn't unlock) ",
                                 c["summary"])]

        def notified(prefix, before):
            got = [x for x in summaries()[before:] if x.startswith(prefix)]
            return got

        saved = klipper("getClipboardContents")
        saved = saved[:-1] if saved.endswith("\n") else saved
        note(f"saved the PC clipboard text ({len(saved)} chars)")
        tag = f"lantern-unlock-{os.getpid()}{int(time.time()) % 100000}"
        ok = False
        try:
            # 1. Right PIN.
            lock()
            before = len(summaries())
            klipper("setClipboardContents", tag)
            copied = time.monotonic()
            got, _ = wait_until("'Unlock your' notification", 10,
                                lambda: notified("Unlock your", before), interval=0.1)
            lag = time.monotonic() - copied
            note(f"Notify {got[0]!r} {lag:.1f} s after the copy")
            check(got[0] == f"Unlock your {name}", f"summary {got[0]!r}")
            check(lag <= 3.0, f"notification after {lag:.1f} s (> 3 s)")
            ask(f"Click 'Enter PIN…' in the notification and type {name}'s PIN "
                f"(waiting up to {MANUAL_WAIT} s).")
            journal_since = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
            _, secs = wait_until("deviceLocked=0 after the PIN", MANUAL_WAIT, lambda: locked() is False,
                                 interval=0.2)
            unlocked_at = time.time()
            sent = [l for l in sh("journalctl", "--user", "-u", UNIT, "--since", journal_since,
                                  "-o", "short-unix", "--no-pager").splitlines()
                    if "unlock sent to the helper" in l]
            check(sent, "no 'unlock sent to the helper' in lanternd's journal")
            took = unlocked_at - float(sent[-1].split()[0])
            note(f"deviceLocked=0 {took:.1f} s after lanternd sent the unlock")
            check(took <= 5.0, f"unlocked {took:.1f} s after the unlock was sent (> 5 s)")
            want = session_panel()
            wait_until(f"panel {want} after the unlock", 5,
                       lambda: phone_state()["panel"] == want, interval=0.3)
            note(f"panel {want} after the unlock")
            _, since = self._test_window("unlock-paste", "tap:0.5,0.15;key:Ctrl+V;close", 40)
            texts = [m for _, m in logcat_since(since, ["LanternTest"])]
            for t in texts:
                note(f"LanternTest: {t}")
            check(f"text={tag}" in texts, "the PC copy made while locked is not on the phone")
            # 2. Wrong PIN, then the right one through "Try again".
            lock()
            since = phone_now()
            before = len(summaries())
            klipper("setClipboardContents", tag + "-2")
            wait_until("'Unlock your' notification (second stretch)", 10,
                       lambda: notified("Unlock your", before), interval=0.1)
            ask(f"Click 'Enter PIN…' and type a WRONG PIN (waiting up to {MANUAL_WAIT} s).")
            got, _ = wait_until("'That PIN didn't unlock'", MANUAL_WAIT,
                                lambda: notified("That PIN didn't unlock", before), interval=0.2)
            note(f"Notify {got[0]!r}")
            check(got[0] == f"That PIN didn't unlock {name}", f"summary {got[0]!r}")
            check(locked() is True, "the phone unlocked with a wrong PIN?")
            still = [m for _, m in logcat_since(since, ["lantern"]) if m == "unlock: still locked"]
            check(len(still) == 1, f"{len(still)} 'unlock: still locked' lines, want 1")
            wait_until(f"panel {want} after the wrong PIN", 5,
                       lambda: phone_state()["panel"] == want, interval=0.3)
            note(f"panel {want} after the wrong PIN")
            ask(f"Click 'Try again' and type the right PIN (waiting up to {MANUAL_WAIT} s).")
            wait_until("deviceLocked=0 after 'Try again'", MANUAL_WAIT, lambda: locked() is False,
                       interval=0.2)
            note("unlocked through 'Try again'")
            ok = True
        finally:
            with cleanup_block():
                def restore():
                    klipper("setClipboardContents", saved)
                    note("restored the PC clipboard text")

                cleanup(ok, ("restore the PC clipboard", restore),
                        ("stop the notification monitor",
                         lambda: monitor.__exit__(None, None, None)),
                        ("disable the test screen", lambda: test_activity(False)))

    def swipe_phone_never_prompts(self):
        """A phone without a PIN (the Xiaomi: swipe or no lock screen) never gets the unlock
        prompt. First restarts lanternd: for 10 s after ready (a fresh session reads the lock at
        session-up) no `lock: phone locked` helper line and no "Unlock ..." Notify. Then copies on
        the PC and on the phone as item 13 does, and checks: no `lock: phone
        locked` line in the helper log, no "phone locked" in lanternd's journal, the tray menu
        (lanternd's view) not locked (no row label starting with "Unlock", none equal to
        "Locked"), and no Notify
        titled "Unlock ..." on the session bus during the copies and 5 s after."""
        check(SERIAL != "ZD222LMDFV",
              "item 22 is for a phone without a PIN (the Xiaomi), not the PIN-locked Motorola")
        wait_ready(15)
        st = status()
        check(st.get("serial") == SERIAL, f"lanternd serves {st.get('serial')}, not {SERIAL}")
        since = phone_now()
        journal_since = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
        # Lantern's Notify calls on the real session bus (NotifyMonitor keeps no other app's).
        # Only matched summaries are ever printed.
        monitor = NotifyMonitor("22").__enter__()
        try:
            # 1. Session-up (Plan 4c): a fresh session reads the lock at once; a swipe phone
            # never reads as locked, so nothing asks for a PIN in the 10 s after ready.
            restarted = phone_now()
            systemctl("restart", UNIT)
            _, secs = wait_ready(15)
            note(f"lanternd restarted; ready {secs:.1f} s after")
            time.sleep(10)
            at_up = [m for _, m in logcat_since(restarted, ["lantern"])
                     if m.startswith("lock: phone locked")]
            check(not at_up, f"helper lock lines at session-up on a swipe phone: {at_up}")
            at_up_notes = [c["summary"] for c in monitor.calls()
                           if c["member"] == "Notify" and c["summary"].startswith("Unlock ")]
            check(not at_up_notes, f"unlock notifications at session-up: {at_up_notes}")
            note("session-up: no lock line, no Unlock notification for 10 s after ready")
            # 2. Copy on the PC and on the phone (item 13's path; it restores the clipboard).
            self.clipboard_both_ways()
            time.sleep(5)
        finally:
            with cleanup_block():
                monitor.__exit__(None, None, None)
        # 3. Nothing saw a lock.
        locked_lines = [m for _, m in logcat_since(since, ["lantern"]) if m.startswith("lock:")]
        check(not locked_lines, f"helper lock lines on a swipe phone: {locked_lines}")
        journal = [l for l in sh("journalctl", "--user", "-u", UNIT, "--since", journal_since,
                                 "--no-pager").splitlines() if "phone locked" in l]
        check(not journal, f"lanternd logged a lock: {journal}")
        unlock_notes = [c["summary"] for c in monitor.calls() if c["member"] == "Notify"
                        and re.match(r"(Unlock your|That PIN didn't unlock|Couldn't unlock) ",
                                     c["summary"])]
        check(not unlock_notes, f"unlock notifications on a swipe phone: {unlock_notes}")
        note("no lock line, no 'phone locked', no Unlock notification")
        # 4. lanternd's view: the tray (its bus name is taken now, after any restart).
        pid = systemctl("show", "-p", "MainPID", "--value", UNIT).strip()
        check(pid not in ("", "0"), f"{UNIT} is not running")
        out = sh("busctl", "--user", "--json=short", "call", f"org.kde.StatusNotifierItem-{pid}-1",
                 "/MenuBar", "com.canonical.dbusmenu", "GetLayout", "iias", "--", "0", "-1", "0")
        _, (_, _, children) = json.loads(out)["data"]
        rows = {c["data"][0]: c["data"][1].get("label", {}).get("data", "") for c in children}
        note(f"tray rows: {rows}")
        check(not any(l.startswith("Unlock") for l in rows.values()),
              f"the tray shows an Unlock row: {rows}")
        check("Locked" not in rows.values(), f"the tray says locked: {rows}")

    # --- Plan 4b ---------------------------------------------------------------------------

    def per_phone_folders(self):
        """The menu has a TOP-LEVEL category for this phone, named after it (Plasma 6 Kickoff
        flattens nested submenus, so there is no "Phone" parent): `lantern.menu` holds it as a
        direct child of Applications, Lantern's old `lantern-phone.directory` is gone, and
        `kbuildsycoca6 --menutest` lists this phone's entries under `<device_name>/` only. This
        phone's entries open with --phone; no entry is a shared (X-Lantern-Serials) one any
        more; a foreign lantern.*.desktop survives a restart and a full sync byte for byte."""
        foreign = applications_dir() / "lantern.dev.lantern.test.foreign.desktop"
        check(not foreign.exists(), f"{foreign} exists before the test")
        planted = ("[Desktop Entry]\nType=Application\nName=Not Lantern's\nExec=true\n"
                   "X-Lantern-Package=dev.lantern.test.foreign\nX-Lantern-User=0\n").encode()
        ok = False
        try:
            # 1. Someone else's file with a Lantern-like name (no X-Lantern-Serial=).
            foreign.parent.mkdir(parents=True, exist_ok=True)
            foreign.write_bytes(planted)
            # 2. A fresh lanternd and a full sync.
            systemctl("restart", UNIT)
            _, secs = wait_ready(15)
            _, csecs = wait_until("companion ready", 10,
                                  lambda: status().get("companion") == "ready")
            note(f"ready {secs:.1f} s, companion ready {csecs:.1f} s after; "
                 "waiting 10 s for the full sync")
            time.sleep(10)
            t = tag(SERIAL)
            # 3. This phone's category, a direct child of Applications; no "Phone" parent.
            menu = menus_dir() / "lantern.menu"
            check(menu.exists(), f"{menu} is missing")
            root = ET.fromstring(menu.read_text(errors="replace"))
            check(root.tag == "Menu" and root.findtext("Name") == "Applications",
                  f"{menu.name}: the root is not the Applications menu")
            top = {m.findtext("Name"): m for m in root.findall("Menu")}
            note(f"{menu.name}: top-level menus {sorted(top)}")
            check("Phone" not in top, f"{menu.name} still nests phones under 'Phone'")
            mine = top.get(f"lantern-{t}")
            check(mine is not None, f"{menu.name} has no top-level menu lantern-{t}")
            assert mine is not None
            check(mine.findtext("Directory") == f"lantern-phone-{t}.directory",
                  f"lantern-{t} Directory={mine.findtext('Directory')!r}")
            check(mine.findtext("Include/Category") == f"X-Lantern-{t}",
                  f"lantern-{t} gathers {mine.findtext('Include/Category')!r}")
            legacy = directories_dir() / "lantern-phone.directory"
            lantern_wrote = "[Desktop Entry]\nType=Directory\nName=Phone\nIcon=smartphone\n"
            check(not (legacy.exists() and legacy.read_text(errors="replace") == lantern_wrote),
                  f"Lantern's old {legacy.name} is still there")
            # 4. Its folder, named after the phone.
            device = adb("shell", "settings get global device_name").strip()
            folder = directories_dir() / f"lantern-phone-{t}.directory"
            check(folder.exists(), f"{folder} is missing")
            keys = read_keys(folder)
            note(f"{folder.name}: Name={keys.get('Name')!r} (device_name {device!r})")
            check(keys.get("Name") == device, f"folder Name={keys.get('Name')!r}, want {device!r}")
            check(keys.get("X-Lantern-Serial") == SERIAL,
                  f"folder X-Lantern-Serial={keys.get('X-Lantern-Serial')!r}")
            # 4b. What KDE builds from it: this phone's entries sit in a top-level category
            # named after the phone (`--menutest` prints `<path>/\t<file>`; it writes no cache,
            # and gets a scratch XDG_CACHE_HOME anyway).
            cache = LOG_DIR / "menutest-cache"
            cache.mkdir(exist_ok=True)
            out = sh("kbuildsycoca6", "--menutest", timeout=60,
                     env={**os.environ, "XDG_CACHE_HOME": str(cache)})
            ours = {p.name for p in applications_dir().glob("lantern.*.desktop")
                    if read_keys(p).get("X-Lantern-Serial") == SERIAL}
            paths = {}
            for l in out.splitlines():
                cols = l.split("\t")
                if len(cols) >= 2 and cols[1] in ours:
                    paths.setdefault(cols[0], 0)
                    paths[cols[0]] += 1
            note(f"kbuildsycoca6 --menutest: {SERIAL}'s entries under {paths}")
            check(paths and set(paths) == {f"{device}/"},
                  f"{SERIAL}'s entries are under {sorted(paths)}, want only {device + '/'!r}")
            # 5. This phone's Settings entry opens on this phone.
            found = entry_for(SERIAL, SETTINGS)
            check(found is not None, f"no menu entry of {SETTINGS} for {SERIAL}")
            assert found is not None
            path, entry = found
            note(f"{path.name}: Exec={entry.get('Exec')}")
            check(f" open --phone {SERIAL} " in entry.get("Exec", ""),
                  f"Exec={entry.get('Exec')!r} lacks --phone {SERIAL}")
            # 6. No shared entries are left.
            shared = [p.name for p in sorted(applications_dir().glob("lantern.*.desktop"))
                      if "\nX-Lantern-Serials=" in "\n" + p.read_text(errors="replace")]
            check(not shared, f"shared entries left: {shared}")
            # 7. The foreign file is untouched.
            check(foreign.exists() and foreign.read_bytes() == planted,
                  f"{foreign.name} was changed or removed")
            note(f"{foreign.name} unchanged")
            ok = True
        finally:
            with cleanup_block():
                # 8.
                cleanup(ok, ("remove the planted file", lambda: foreign.unlink(missing_ok=True)))


    def autoconnect_on_remembers_off(self):
        """With `autoconnect = true` (and LANTERN_SERIAL lifted, a 0 ms unplug grace): a phone
        switched off stays off across a replug and a lanternd restart; `lantern connect` turns
        it back on, and a replug then reconnects it by itself. Manual: Sahaj replugs the phone
        twice (`replug`). Refused while another phone is attached."""
        check(MANUAL_RUN, "item 24 needs two real replugs: run it with --manual")
        only_this_phone("24")
        # The originals now, while the suite's phone is served: read later (inside restored())
        # it would stop and start lanternd with the phone switched off.
        baseline()
        path = settings_file()
        saved_file = path.read_bytes() if path.exists() else None
        note(f"{path}: " + (f"saved ({len(saved_file)} bytes)" if saved_file is not None
                            else "absent"))

        def restore_file():
            if saved_file is None:
                path.unlink(missing_ok=True)
            else:
                path.write_bytes(saved_file)

        def stays_off(secs):
            # Right after a `systemctl restart` the new lanternd has no socket yet ("lanternd is
            # not running"): tolerated only until it first answers, then every poll must work.
            wait_daemon(15)
            deadline = time.monotonic() + secs
            while time.monotonic() < deadline:
                now = status()
                check(phone_status(SERIAL).get("state") == "off",
                      f"phone not off: {json.dumps(now)}")
                check(not (now["state"] == "ready" and now["serial"] == SERIAL),
                      f"the phone connected while off: {json.dumps(now)}")
                time.sleep(1)

        env = manager_env(set={"LANTERN_UNPLUG_GRACE_MS": "0"}, unset=["LANTERN_SERIAL"])
        ok = False
        entered = False
        try:
            # 1. Autoconnect on; the live flag set earlier in the suite reconnects the phone.
            text = (saved_file or b"").decode(errors="replace")
            lines = [l for l in text.splitlines() if not re.match(r"\s*autoconnect\s*=", l)]
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("\n".join(lines + ["autoconnect = true"]) + "\n")
            # __enter__ puts the environment back itself if it fails part-way.
            env.__enter__()
            entered = True
            _, secs = wait_ready(15)
            note(f"autoconnect on: ready {secs:.1f} s after the restart")
            # 2. Switched off: the phone is restored within 5 s.
            note(f"lantern disconnect {SERIAL}: {lantern_cmd('disconnect', SERIAL)}")
            wait_until("phone restored", 5, lambda: restored(phone_state()), interval=0.2)
            # 3. A replug leaves it off.
            replug()
            stays_off(15)
            note("off for 15 s after the replug")
            # 4. So does a lanternd restart.
            systemctl("restart", UNIT)
            stays_off(15)
            note("off for 15 s after a lanternd restart")
            # 5. Connect: ready.
            note(f"lantern connect {SERIAL}: {lantern_cmd('connect', SERIAL)}")
            _, secs = wait_ready(15)
            note(f"ready {secs:.1f} s after connect")
            # 6. A replug reconnects it by itself.
            replug()
            _, secs = wait_ready(20)
            note(f"ready again {secs:.1f} s after the replug")
            ok = True
        finally:
            with cleanup_block():
                # 7. The file, then the environment (restarts lanternd); lanternd left ready. A
                # failure in 3-5 may have left the phone off: connect it again once the restarted
                # lanternd answers (wait_ready alone passes through LANTERN_SERIAL, which ignores
                # the off flag).
                steps = [("restore settings.toml", restore_file)]
                if entered:
                    steps.append(("restore lanternd's environment",
                                  lambda: env.__exit__(None if ok else Fail, None, None)))
                if not ok:
                    steps.append(("lantern connect", lambda: lantern_connect_when_up()))
                steps.append(("lanternd ready", lambda: wait_ready(20)))
                cleanup(ok, *steps)


    def autoconnect_off_asks_on_plug(self):
        """With `autoconnect = false` (and LANTERN_SERIAL lifted, a 0 ms unplug grace): the
        restart reconnects the phone through its `live` flag without a "plugged in" notice; a
        replug then asks: a Notify "<phone> is plugged in" within 5 s, the phone waiting and
        restored; clicking its tray row connects it. Manual: Sahaj replugs the phone once (`replug`).
        Refused while another phone is attached."""
        check(MANUAL_RUN, "item 25 needs a real replug: run it with --manual")
        only_this_phone("25")
        baseline()  # the originals now, while the suite's phone is served (see item 24)
        path = settings_file()
        saved_file = path.read_bytes() if path.exists() else None
        note(f"{path}: " + (f"saved ({len(saved_file)} bytes)" if saved_file is not None
                            else "absent"))

        def restore_file():
            if saved_file is None:
                path.unlink(missing_ok=True)
            else:
                path.write_bytes(saved_file)

        device = device_name()
        summary = f"{device} is plugged in"
        env = manager_env(set={"LANTERN_UNPLUG_GRACE_MS": "0"}, unset=["LANTERN_SERIAL"])
        ok = False
        entered = False
        with NotifyMonitor("25") as mon:
            try:
                # 1. Autoconnect off; the restart reconnects the phone through its live flag.
                edit_settings(saved_file, "autoconnect", "false")
                env.__enter__()  # puts the environment back itself if it fails part-way
                entered = True
                _, secs = wait_ready(15)
                note(f"autoconnect off: ready {secs:.1f} s after the restart (live flag)")
                time.sleep(5)
                check(not mon.matching(summary), f"{summary!r} after a restart")
                note(f"no {summary!r} for 5 s after the restart")
                # 2. A replug asks instead of connecting.
                before = len(mon.notifies())
                replug()
                got, secs = wait_until(f"Notify {summary!r}", 5,
                                       lambda: mon.matching(summary, before), interval=0.2)
                note(f"Notify {got[0][0]!r} {secs:.1f} s after the phone came back")
                wait_until("phone restored", 5, lambda: restored(phone_state()), interval=0.2)
                deadline = time.monotonic() + 10
                while time.monotonic() < deadline:
                    p = phone_status(SERIAL)
                    check(p.get("state") == "waiting", f"phone not waiting: {json.dumps(p)}")
                    check(restored(phone_state()), "the phone is not restored while waiting")
                    time.sleep(1)
                note("waiting and restored for 10 s after the replug")
                # 3. Its tray row connects it (the bus name is taken after the restart).
                name = tray_name()
                (row, menu), _ = wait_until(f"a checkmark row {device!r}", 15,
                                            lambda: tray_phone_row(name, device))
                note(f"the phone's row is {row}: {menu[row]}")
                tray_click(name, row)
                _, secs = wait_ready(15)
                note(f"ready {secs:.1f} s after the tray click")
                ok = True
            finally:
                with cleanup_block():
                    # 4. The file, then the environment (restarts lanternd); lanternd left ready.
                    steps = [("restore settings.toml", restore_file)]
                    if entered:
                        steps.append(("restore lanternd's environment",
                                      lambda: env.__exit__(None if ok else Fail, None, None)))
                    if not ok:
                        steps.append(("lantern connect", lambda: lantern_connect_when_up()))
                    steps.append(("lanternd ready", lambda: wait_ready(20)))
                    cleanup(ok, *steps)

    def connect_from_entry_opens_app(self):
        """Manual (Sahaj clicks Connect; real desktop, not --nested: lanternd opens the window
        on the session it runs in). LANTERN_SERIAL lifted, a 0 ms unplug grace. The phone is
        disconnected in Lantern; `lantern open --phone SERIAL com.android.settings` exits 1
        within 5 s and a Notify "Connect your <phone>" with the `connect` action follows within
        5 s; after the click the phone is ready within 20 s, Settings opens in a window of its
        own app_id within 20 s, and 10 s later lanternd lists exactly one Settings window. The
        window is closed through KWin. Refused while another phone is attached."""
        check(not NESTED, "item 26 needs the real desktop: lanternd opens the window there")
        only_this_phone("26")
        baseline()  # the originals now, while the suite's phone is served (see item 24)
        path = settings_file()
        saved_file = path.read_bytes() if path.exists() else None
        note(f"{path}: " + (f"saved ({len(saved_file)} bytes)" if saved_file is not None
                            else "absent"))

        def restore_file():
            if saved_file is None:
                path.unlink(missing_ok=True)
            else:
                path.write_bytes(saved_file)

        def settings_windows():
            return [w for w in status()["windows"] if w["pkg"] == SETTINGS]

        def close_settings():
            if settings_windows():
                kwin_on(SETTINGS, CLOSE, "lantern_close")
                wait_until("Settings window gone", 10, lambda: not settings_windows())

        summary = f"Connect your {device_name()}"
        env = manager_env(set={"LANTERN_UNPLUG_GRACE_MS": "0"}, unset=["LANTERN_SERIAL"])
        ok = False
        entered = False
        with NotifyMonitor("26") as mon:
            try:
                env.__enter__()  # puts the environment back itself if it fails part-way
                entered = True
                _, secs = wait_ready(15)
                note(f"ready {secs:.1f} s after the restart (live flag)")
                # 1. Disconnected in Lantern: the phone is restored.
                note(f"lantern disconnect {SERIAL}: {lantern_cmd('disconnect', SERIAL)}")
                wait_until("phone restored", 5, lambda: restored(phone_state()), interval=0.2)
                # 2. The open is refused and offered.
                before = len(mon.notifies())
                t0 = time.monotonic()
                r = subprocess.run([LANTERN, "open", "--phone", SERIAL, SETTINGS],
                                   capture_output=True, text=True, timeout=5)
                took = time.monotonic() - t0
                note(f"lantern open --phone {SERIAL} {SETTINGS}: exit {r.returncode} "
                     f"after {took:.1f} s")
                check(r.returncode == 1, f"lantern open exited {r.returncode}, want 1")
                got, secs = wait_until(f"Notify {summary!r}", 5,
                                       lambda: mon.matching(summary, before), interval=0.2)
                note(f"Notify {got[0][0]!r} {secs:.1f} s after the open exited; "
                     f"actions {got[0][1]}")
                check("connect" in got[0][1][::2], f"no `connect` action: {got[0][1]}")
                # 3. Sahaj clicks Connect.
                ask(f"Click Connect on the notification {summary!r} "
                    f"(waiting up to {MANUAL_WAIT} s).")
                # 4. Connected, and Settings opens once. The click clears `off` at once.
                _, secs = wait_until("the Connect click", MANUAL_WAIT,
                                     lambda: phone_status(SERIAL).get("state") != "off",
                                     interval=0.2)
                note(f"clicked {secs:.1f} s after the prompt")
                _, secs = wait_ready(20)
                note(f"ready {secs:.1f} s after the click")
                want = f"resourceClass={app_id_of(SETTINGS)} "
                lines, secs = wait_until(
                    "the Settings window", 20,
                    lambda: [l for l in kwin_on(SETTINGS, DESCRIBE, "lantern_describe")
                             if l.startswith(want)])
                note(f"{lines[0]} ({secs:.1f} s after ready)")
                time.sleep(10)
                wins = settings_windows()
                check(len(wins) == 1, f"{len(wins)} Settings windows after 10 s: {wins}")
                # 5. Closed through KWin.
                close_settings()
                note("Settings closed through KWin")
                ok = True
            finally:
                with cleanup_block():
                    steps = [("close Settings", close_settings),
                             ("restore settings.toml", restore_file)]
                    if entered:
                        steps.append(("restore lanternd's environment",
                                      lambda: env.__exit__(None if ok else Fail, None, None)))
                    if not ok:
                        steps.append(("lantern connect", lambda: lantern_connect_when_up()))
                    steps.append(("lanternd ready", lambda: wait_ready(20)))
                    cleanup(ok, *steps)


    def unlock_prompt_at_connect(self):
        """Manual, PIN-locked phone (Motorola ZD222LMDFV, as item 21). With `screen_off = true`
        and the phone locked, a lanternd restart alone (no copy, no open) gives "Unlock your
        <name>" within 10 s of ready, and the helper logs `lock: phone locked (session)`. After
        Sahaj types the PIN (the journal's `unlock result ok=true`), the phone stays unlocked
        for 5 minutes with the same session (same helper sha) and the panel `Off`. settings.toml
        is restored and lanternd restarted afterwards."""
        check(SERIAL == "ZD222LMDFV",
              f"item 27 needs the PIN-locked Motorola: LANTERN_SERIAL=ZD222LMDFV (got {SERIAL}), "
              "and `systemctl --user set-environment LANTERN_SERIAL=ZD222LMDFV` + restart lanternd")
        name = device_name()
        note(f"phone name: {name}")
        path = settings_file()
        saved_file = path.read_bytes() if path.exists() else None
        note(f"{path}: " + (f"saved ({len(saved_file)} bytes)" if saved_file is not None
                            else "absent"))

        def restore_file():
            if saved_file is None:
                path.unlink(missing_ok=True)
                note(f"removed {path} (it was absent)")
            else:
                path.write_bytes(saved_file)
                note(f"restored {path}")

        def restart_ready():
            systemctl("restart", UNIT)
            _, secs = wait_ready(20)
            note(f"lanternd restarted with the saved settings; ready {secs:.1f} s after")

        ok = False
        try:
            # 1. The panel goes off with the session.
            edit_settings(saved_file, "screen_off", "true")
            # 2. Lock the phone.
            adb("shell", "input", "keyevent", "KEYCODE_SLEEP")
            _, secs = wait_until("deviceLocked=1", 15, lambda: device_locked() is True,
                                 interval=0.3)
            note(f"phone locked {secs:.1f} s after KEYCODE_SLEEP")
            with NotifyMonitor("27") as mon:
                # 3. A new session, nothing else.
                t0 = phone_now()
                journal_since = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
                systemctl("restart", UNIT)
                st, secs = wait_ready(20)
                sha = st.get("helper")
                note(f"lanternd restarted; ready {secs:.1f} s after")
                # 4. The prompt comes from the session-up read alone.
                want = f"Unlock your {name}"
                _, nsecs = wait_until(f"Notify {want!r}", 10,
                                      lambda: mon.matching(want), interval=0.2)
                note(f"Notify {want!r} {nsecs:.1f} s after ready")
                lines = [m for _, m in logcat_since(t0, ["lantern"])
                         if m.startswith("lock: phone locked")]
                check("lock: phone locked (session)" in lines,
                      f"no 'lock: phone locked (session)' in the helper log: {lines}")
                note("helper: lock: phone locked (session)")
                # 5. Sahaj types the PIN.
                _, secs = wait_until("deviceLocked=0 after the PIN", MANUAL_WAIT,
                                     lambda: device_locked() is False, interval=0.5)
                note(f"deviceLocked=0 after {secs:.1f} s")
                wait_journal(r"unlock result.*ok=true", journal_since, 30)
                note("journal: unlock result ok=true")
            # 6. Five quiet minutes: still unlocked, same session, panel off.
            pids = set(phone_state()["helper_pids"])
            for n in range(10):
                time.sleep(30)
                check(device_locked() is False, f"locked again after {30 * (n + 1)} s")
                s = status()
                check(s.get("state") == "ready" and s.get("serial") == SERIAL,
                      f"not ready after {30 * (n + 1)} s: {s.get('state')}")
                check(s.get("helper") == sha, f"helper changed after {30 * (n + 1)} s")
                ph = phone_state()
                check(set(ph["helper_pids"]) == pids,
                      f"helper pids {sorted(pids)} -> {ph['helper_pids']} after {30 * (n + 1)} s")
                panel = ph["panel"]
                check(panel == "Off", f"panel {panel} after {30 * (n + 1)} s, want Off")
            note("5 minutes: unlocked, same helper, panel Off")
            ok = True
        finally:
            with cleanup_block():
                # 7. Back as before.
                cleanup(ok, ("restore settings.toml", restore_file),
                        ("restart lanternd", restart_ready))

    # --- two phones live at once (--pair; S = SERIAL, O = OTHER) -----------------------------

    def _pair_settings(self, phone, tag):
        """A Settings window on `phone` (--phone), opened within 20 s."""
        w = Window(SETTINGS, tag, phone=phone)
        wait_until(f"Settings opened on {phone}", 20, lambda: w.find("opened"))
        note(f"{phone}: opened {w.find('opened')[0][1]}")
        return w

    def _close_pair_settings(self, windows):
        """Closes the Settings windows through KWin (each phone's app_id), then their processes."""
        for phone, w in windows:
            if w.p.poll() is None:
                try:
                    kwin_on(SETTINGS, CLOSE, "lantern_close", serial=phone)
                    w.wait_exit(10)
                except Fail as e:
                    note(f"close Settings on {phone}: {e}")
            w.kill()

    def two_phones_live(self):
        """Item 28: Settings open on both phones at once, as two windows, displays and forwards
        of their own; a second open on S focuses its window."""
        windows = []
        ok = False
        with two_phones():
            try:
                # 1. Both opened.
                for phone, tag in ((SERIAL, "s-settings"), (OTHER, "o-settings")):
                    windows.append((phone, self._pair_settings(phone, tag)))
                # 2. lanternd lists both, with distinct ids and their phones.
                wins = [x for x in status()["windows"] if x["pkg"] == SETTINGS]
                note(f"status windows: {wins}")
                check(sorted(x.get("phone") for x in wins) == sorted([SERIAL, OTHER]),
                      f"status windows {wins}")
                check(len({x["id"] for x in wins}) == 2, f"window ids not distinct: {wins}")
                # 3. KWin has one window per phone, each with its phone's app_id.
                ids = {p: app_id_of(SETTINGS, p) for p in (SERIAL, OTHER)}
                check(ids[SERIAL] != ids[OTHER], f"same app_id on both phones: {ids}")
                for phone in (SERIAL, OTHER):
                    desc, _ = wait_until(
                        f"KWin lists {phone}'s window", 5,
                        lambda p=phone: (d := kwin_on(SETTINGS, DESCRIBE, "lantern_describe",
                                                      serial=p)) and "count=1" in d[0] and d,
                        interval=0.3)
                    note(f"kwin {phone}: {desc[1] if len(desc) > 1 else desc}")
                    check(f"resourceClass={ids[phone]} " in desc[1],
                          f"{phone}: app_id mismatch, want {ids[phone]}: {desc[1]}")
                # 4. One lantern display on each phone; 5. one lantern forward per serial.
                counts = {}
                for phone in (SERIAL, OTHER):
                    displays = lantern_displays(phone)
                    counts[phone] = len(displays)
                    note(f"{phone} lantern displays: {displays}")
                    check(len(displays) == 1, f"{phone}: {len(displays)} lantern displays")
                    forwards = phone_state(phone)["forwards"]
                    note(f"{phone} forwards: {forwards}")
                    check(len(forwards) == 1, f"{phone}: lantern forwards {forwards}")
                # 6. A second open on S focuses its window: exit 0 within 5 s, no new display.
                second = Window(SETTINGS, "s-settings-second", phone=SERIAL)
                code = second.wait_exit(5)
                second.kill()
                check(code == 0, f"second open on {SERIAL} exited {code}")
                check(len(lantern_displays(SERIAL)) == counts[SERIAL],
                      f"{SERIAL}: displays {lantern_displays(SERIAL)} after the second open")
                # 7. Both closed through KWin.
                self._close_pair_settings(windows)
                for phone, w in windows:
                    check(w.p.poll() is not None, f"{phone}'s window still runs")
                ok = True
            finally:
                with cleanup_block():
                    cleanup(ok, ("close both Settings windows",
                                 lambda: self._close_pair_settings(windows)))

    def clipboard_fans_out(self):
        """Item 29 (both phones unlocked): a PC copy reaches both phones; a copy on one phone
        reaches the PC and the other phone, never back to itself. Logs carry lengths only, so
        each step's text has its own length."""
        tag = f"{os.getpid()}{int(time.time()) % 100000}"
        ok = False
        with two_phones():
            saved = klipper("getClipboardContents")
            saved = saved[:-1] if saved.endswith("\n") else saved
            note(f"saved the PC clipboard text ({len(saved)} chars)")
            try:
                # 1. PC -> both phones.
                pc_text = f"fan-pc-{tag}"
                since = {p: phone_now(p) for p in (SERIAL, OTHER)}
                klipper("setClipboardContents", pc_text)
                want = f"clip: PC clipboard ({len(pc_text)} chars) set on the phone"
                for phone in (SERIAL, OTHER):
                    _, secs = wait_until(f"PC clipboard set on {phone}", 5, lambda p=phone: [
                        m for _, m in logcat_since(since[p], ["lantern"], p) if m == want],
                        interval=0.3)
                    note(f"{phone}: {want!r} within {secs:.1f} s")
                # 2. S copies; 3. O copies. Distinct lengths per step.
                for n, (src, dst) in enumerate(((SERIAL, OTHER), (OTHER, SERIAL)), 1):
                    text = f"fan-{'x' * n * 3}-{tag}"
                    check(len(text) != len(pc_text), "step texts need their own lengths")
                    test_activity(True, src)
                    wait_until(f"test screen in {src}'s launcher", 5,
                               lambda p=src: test_activity_listed(p), interval=0.2)
                    since = {p: phone_now(p) for p in (SERIAL, OTHER)}
                    w = Window(COMPANION, f"fan-{n}", phone=src,
                               debug_input=("focus;" if NESTED else "") +
                               f"tap:0.5,0.15;key:Ctrl+A;text:{text};key:Ctrl+A;key:Ctrl+C;close")
                    try:
                        wait_until(f"test screen opened on {src}", 15, lambda: w.find("opened"))
                        wait_until(f"Klipper holds {src}'s copy", 40,
                                   lambda: klipper("getClipboardContents").rstrip("\n") == text,
                                   interval=0.05)
                        got = time.monotonic()
                        want = f"clip: PC clipboard ({len(text)} chars) set on the phone"
                        _, secs = wait_until(f"{src}'s copy set on {dst}", 3, lambda: [
                            m for _, m in logcat_since(since[dst], ["lantern"], dst)
                            if m == want], interval=0.3)
                        note(f"{src} -> PC -> {dst}: {want!r} {secs:.1f} s after Klipper")
                        time.sleep(max(0.0, 5 - (time.monotonic() - got)))
                        echoed = [m for _, m in logcat_since(since[src], ["lantern"], src)
                                  if f"({len(text)} chars) set on the phone" in m]
                        check(not echoed, f"{src} got its own copy back: {echoed}")
                        note(f"{src}: no echo of its copy for 5 s")
                        code = w.wait_exit(15)
                    finally:
                        with cleanup_block():
                            w.kill()
                    check(code == 0, f"test screen window on {src} exited {code}")
                ok = True
            finally:
                with cleanup_block():
                    # The user's clipboard first; disabling a test screen fails exactly when that
                    # phone dropped.
                    def restore():
                        klipper("setClipboardContents", saved)
                        note("restored the PC clipboard text")
                    cleanup(ok, ("restore the PC clipboard", restore),
                            (f"disable {SERIAL}'s test screen",
                             lambda: test_activity(False, SERIAL)),
                            (f"disable {OTHER}'s test screen", lambda: test_activity(False, OTHER)))

    def _other_unchanged(self, pids, window, since):
        """O's helper pids are `pids`, its Settings window runs and lanternd lists it, and the
        journal since `since` has no `session closed` for O."""
        now = phone_state(OTHER)["helper_pids"]
        check(set(now) == set(pids), f"{OTHER}'s helper pids {sorted(pids)} -> {sorted(now)}")
        check(window.p.poll() is None, f"{OTHER}'s Settings window exited")
        wins = [x for x in status()["windows"] if x.get("phone") == OTHER]
        check(wins, f"lanternd lists no window on {OTHER}")
        text = sh("journalctl", "--user", "-u", UNIT, "--since", since, "--no-pager", "-o", "cat",
                  timeout=30)
        closed = [l for l in text.splitlines() if "session closed" in l
                  and re.search(rf'serial="?{re.escape(OTHER)}"?(\s|$)', ANSI.sub("", l))]
        check(not closed, f"{OTHER}'s session closed: {closed}")

    def one_phone_failure_isolated(self):
        """Item 30: S's helper killed, then S disconnected: O's helper, window and session stay
        as they are."""
        windows = []
        ok = False
        with two_phones():
            try:
                # 1. O's helper pids and an O Settings window.
                windows.append((OTHER, self._pair_settings(OTHER, "o-settings")))
                o_pids = phone_state(OTHER)["helper_pids"]
                s_pids = phone_state(SERIAL)["helper_pids"]
                note(f"helper pids: {SERIAL} {s_pids}, {OTHER} {o_pids}")
                check(o_pids and s_pids, "a phone has no helper")
                # 2. S's helper killed (one quoted string for the phone's shell).
                since = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
                adb("shell", "kill -9 $(pgrep -f '^app_process / dev[.]lantern[.]helper[.]Main')",
                    serial=SERIAL)
                # 3. S ready again with new helper pids.
                def s_back():
                    pids = phone_state(SERIAL)["helper_pids"]
                    return (pids and not set(pids) & set(s_pids)
                            and phone_status(SERIAL).get("state") == "ready" and pids)
                pids, secs = wait_until(f"{SERIAL} ready with a new helper", 20, s_back,
                                        interval=0.5)
                note(f"{SERIAL} ready again after {secs:.1f} s, helper pids {pids}")
                # 4. O untouched.
                self._other_unchanged(o_pids, windows[0][1], since)
                note(f"{OTHER}: same helper, window open, no session closed")
                # 5. Disconnect S: O untouched; then connect S again.
                note(f"lantern disconnect {SERIAL}: {lantern_cmd('disconnect', SERIAL)}")
                wait_phone(f"{SERIAL} released", 20, released, SERIAL)
                self._other_unchanged(o_pids, windows[0][1], since)
                note(f"{OTHER}: unchanged after {SERIAL}'s Disconnect")
                note(f"lantern connect {SERIAL}: {lantern_cmd('connect', SERIAL)}")
                _, secs = wait_until(f"{SERIAL} ready", 20,
                                     lambda: phone_status(SERIAL).get("state") == "ready",
                                     interval=0.5)
                note(f"{SERIAL} ready {secs:.1f} s after Connect")
                ok = True
            finally:
                with cleanup_block():
                    cleanup(ok, ("close O's Settings window",
                                 lambda: self._close_pair_settings(windows)),
                            (f"lantern connect {SERIAL}", lambda: lantern_cmd("connect", SERIAL)))

    def unplug_one_keeps_other(self):
        """Item 31 (--pair --manual): Sahaj pulls S's cable for at least 15 s; O's session and
        window stay as they are throughout; S connects again after the replug."""
        windows = []
        ok = False
        with two_phones():
            try:
                # 1. An O Settings window.
                windows.append((OTHER, self._pair_settings(OTHER, "o-settings")))
                o_pids = phone_state(OTHER)["helper_pids"]
                since = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
                # 2. S off adb.
                ask(f"Pull {SERIAL}'s cable now and keep it out at least 15 s "
                    f"(waiting up to {MANUAL_WAIT} s).")
                _, secs = wait_until(f"{SERIAL} off adb (cable pulled)", MANUAL_WAIT,
                                     lambda: adb_state(SERIAL) != "device", interval=0.2)
                note(f"{SERIAL} off adb after {secs:.1f} s")
                pulled = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
                # 3. For 15 s: O ready, same helper, window alive.
                end = time.monotonic() + 15
                while time.monotonic() < end:
                    check(phone_status(OTHER).get("state") == "ready",
                          f"{OTHER} not ready: {phone_status(OTHER)}")
                    self._other_unchanged(o_pids, windows[0][1], since)
                    time.sleep(1)
                note(f"{OTHER}: ready, same helper, window open for 15 s")
                # 4. S back; connected by hand (autoconnect is off in the harness).
                ask(f"Plug {SERIAL} back in (waiting up to {MANUAL_WAIT} s).")
                wait_back_on_adb(SERIAL)
                # A replug inside lanternd's unplug grace never ends S's session: not this test.
                try:
                    wait_journal(unplugged_pattern(SERIAL), since=pulled, timeout=5)
                except Fail:
                    raise Fail("plugged back within the unplug grace; redo with the cable out "
                               ">= 15 s") from None
                wait_until(f"lanternd sees {SERIAL}", 20,
                           lambda: phone_status(SERIAL).get("plugged"), interval=0.5)
                note(f"lantern connect {SERIAL}: {lantern_cmd('connect', SERIAL)}")
                _, secs = wait_until(f"{SERIAL} ready", 20,
                                     lambda: phone_status(SERIAL).get("state") == "ready",
                                     interval=0.5)
                note(f"{SERIAL} ready {secs:.1f} s after Connect")
                self._other_unchanged(o_pids, windows[0][1], since)
                ok = True
            finally:
                with cleanup_block():
                    cleanup(ok, ("close O's Settings window",
                                 lambda: self._close_pair_settings(windows)))


    def lock_one_keeps_other(self):
        """Item 32 (--pair --manual; O is the PIN-locked Motorola): O locks while an S Settings
        window is open. A PC copy reaches S at once and O shows its own "Unlock your <name>"
        (tray rows only under O's slot); S's helper and window stay as they are. After Sahaj types
        O's PIN, O gets the held PC copy."""
        check(OTHER == "ZD222LMDFV",
              f"item 32 needs the PIN-locked Motorola as the other phone: "
              f"LANTERN_OTHER_SERIAL=ZD222LMDFV (got {OTHER})")
        windows = []
        ok = False
        with two_phones():
            saved = klipper("getClipboardContents")
            saved = saved[:-1] if saved.endswith("\n") else saved
            note(f"saved the PC clipboard text ({len(saved)} chars)")
            try:
                name = device_name(OTHER)
                note(f"{OTHER}'s name: {name}")
                # 1. An S Settings window.
                windows.append((SERIAL, self._pair_settings(SERIAL, "s-settings")))
                s_pids = phone_state(SERIAL)["helper_pids"]
                since = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
                # 2. Lock O.
                adb("shell", "input", "keyevent", "KEYCODE_SLEEP", serial=OTHER)
                _, secs = wait_until(f"{OTHER} deviceLocked=1", 15,
                                     lambda: device_locked(OTHER) is True, interval=0.3)
                note(f"{OTHER} locked {secs:.1f} s after KEYCODE_SLEEP")
                with NotifyMonitor("32") as mon:
                    # 3. A PC copy of its own length.
                    text = f"lock-one-{os.getpid()}{int(time.time()) % 100000}"
                    t0 = {p: phone_now(p) for p in (SERIAL, OTHER)}
                    klipper("setClipboardContents", text)
                    # 4. Within 10 s of the copy (one deadline for every wait of this step):
                    # O's one notice and journal line, S's copy; S untouched.
                    step4 = time.monotonic() + 10

                    def left():
                        return max(0.0, step4 - time.monotonic())
                    want = f"Unlock your {name}"
                    _, nsecs = wait_until(f"Notify {want!r}", left(), lambda: mon.matching(want),
                                          interval=0.2)
                    note(f"Notify {want!r} {nsecs:.1f} s after the copy")

                    def o_locked_line():
                        out = sh("journalctl", "--user", "-u", UNIT, "--since", since,
                                 "--no-pager", "-o", "cat", timeout=30)
                        return [l for l in out.splitlines() if "phone locked" in l
                                and re.search(rf'serial="?{re.escape(OTHER)}"?(\s|$)',
                                              ANSI.sub("", l))]
                    wait_until(f"journal: phone locked for {OTHER}", left(), o_locked_line)
                    note(f"journal: phone locked for {OTHER}")
                    s_want = f"clip: PC clipboard ({len(text)} chars) set on the phone"
                    _, secs = wait_until(f"the copy set on {SERIAL}", left(), lambda: [
                        m for _, m in logcat_since(t0[SERIAL], ["lantern"], SERIAL)
                        if m == s_want], interval=0.3)
                    note(f"{SERIAL}: {s_want!r} within {secs:.1f} s")
                    now = phone_state(SERIAL)["helper_pids"]
                    check(set(now) == set(s_pids),
                          f"{SERIAL}'s helper pids {sorted(s_pids)} -> {sorted(now)}")
                    check(windows[0][1].p.poll() is None, f"{SERIAL}'s Settings window exited")
                    tray = tray_name()
                    o_row = tray_phone_row(tray, name)
                    check(o_row, f"no tray row for {name}")
                    base, rows = o_row
                    unlock_label = f"Unlock {name}…".replace("_", "__")
                    check(rows.get(base + 1, ("",))[0] == "Locked"
                          and rows.get(base + 2, ("",))[0] == unlock_label,
                          f"{name}'s slot {base}: rows {rows}")
                    stray = [cid for cid, (label, _) in rows.items()
                             if cid // 100 != base // 100
                             and (label == "Locked" or label.startswith("Unlock "))]
                    check(not stray, f"lock rows outside {name}'s slot: {stray}")
                    note(f"tray: Locked / {unlock_label!r} under {name}'s slot only; "
                         f"{SERIAL}: same helper, window open")
                    got = mon.matching(want)
                    check(len(got) == 1, f"{len(got)} Notify {want!r}, want exactly one")
                    # 5. Sahaj types O's PIN; O then gets the held copy. Only O's result counts.
                    ask(f"Click 'Enter PIN…' on 'Unlock your {name}' and type its PIN "
                        f"(waiting up to {MANUAL_WAIT} s).")
                    _, secs = wait_journal(unlock_ok_pattern(OTHER), since, MANUAL_WAIT)
                    note(f"journal: unlock result ok=true for {OTHER} after {secs:.1f} s")
                    o_want = f"clip: held PC copy ({len(text)} chars) set on the phone"
                    _, secs = wait_until(f"the held copy set on {OTHER}", 30, lambda: [
                        m for _, m in logcat_since(t0[OTHER], ["lantern"], OTHER)
                        if m == o_want], interval=0.5)
                    note(f"{OTHER}: {o_want!r} {secs:.1f} s after the unlock result")
                ok = True
            finally:
                with cleanup_block():
                    # 6. The user's clipboard first.
                    def restore():
                        klipper("setClipboardContents", saved)
                        note("restored the PC clipboard text")
                    cleanup(ok, ("restore the PC clipboard", restore),
                            ("close S's Settings window",
                             lambda: self._close_pair_settings(windows)))

    def replug_keeps_requested_app(self):
        """Item 33 (manual; real desktop: lanternd opens the window there). Autoconnect off,
        LANTERN_SERIAL lifted, a 0 ms unplug grace. Sahaj pulls the cable; `lantern open --phone
        SERIAL com.android.settings` exits 1 and a "Connect your <phone>" Notify carries
        `connect`. He plugs the phone in: a "<phone> is plugged in" Notify whose body names
        Settings replaces it. His Connect click logs `Connect clicked ... open=Some((
        "com.android.settings", 0))`; the phone is ready, one Settings window opens within 20 s,
        and lanternd lists exactly one 10 s later. Refused while another phone is attached."""
        check(MANUAL_RUN, "item 33 needs a real unplug and replug: run it with --manual")
        check(not NESTED, "item 33 needs the real desktop: lanternd opens the window there")
        only_this_phone("33")
        baseline()  # the originals now, while the suite's phone is served (see item 24)
        path = settings_file()
        saved_file = path.read_bytes() if path.exists() else None
        note(f"{path}: " + (f"saved ({len(saved_file)} bytes)" if saved_file is not None
                            else "absent"))

        def restore_file():
            if saved_file is None:
                path.unlink(missing_ok=True)
            else:
                path.write_bytes(saved_file)

        def settings_windows():
            return [w for w in status()["windows"] if w["pkg"] == SETTINGS]

        def close_settings():
            if settings_windows():
                kwin_on(SETTINGS, CLOSE, "lantern_close")
                wait_until("Settings window gone", 10, lambda: not settings_windows())

        device = device_name()
        offer, plugged = f"Connect your {device}", f"{device} is plugged in"
        since = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
        env = manager_env(set={"LANTERN_UNPLUG_GRACE_MS": "0"}, unset=["LANTERN_SERIAL"])
        ok = False
        entered = False
        with NotifyMonitor("33") as mon:
            try:
                edit_settings(saved_file, "autoconnect", "false")
                env.__enter__()  # puts the environment back itself if it fails part-way
                entered = True
                _, secs = wait_ready(15)
                note(f"autoconnect off: ready {secs:.1f} s after the restart (live flag)")
                # 1. The cable out: the open is refused and offered.
                ask(f"Pull {SERIAL}'s cable (waiting up to {MANUAL_WAIT} s).")
                _, secs = wait_until(f"{SERIAL} off adb (cable pulled)", MANUAL_WAIT,
                                     lambda: adb_state(SERIAL) != "device", interval=0.2)
                note(f"phone off adb after {secs:.1f} s")
                wait_until("lanternd sees the phone unplugged", 15,
                           lambda: not phone_status(SERIAL).get("plugged"), interval=0.5)
                # Its (0 ms) grace has ended, so nothing closes the offer below.
                _, secs = wait_journal(unplugged_pattern(SERIAL), since, 15)
                note(f"journal: unplugged past the grace ({secs:.1f} s)")
                before = len(mon.notifies())
                r = subprocess.run([LANTERN, "open", "--phone", SERIAL, SETTINGS],
                                   capture_output=True, text=True, timeout=5)
                note(f"lantern open --phone {SERIAL} {SETTINGS}: exit {r.returncode}")
                check(r.returncode == 1, f"lantern open exited {r.returncode}, want 1")
                got, secs = wait_until(f"Notify {offer!r}", 5,
                                       lambda: mon.matching(offer, before), interval=0.2)
                note(f"Notify {offer!r} {secs:.1f} s after the open; actions {got[0][1]}")
                check("connect" in got[0][1][::2], f"no `connect` action: {got[0][1]}")
                # 2. Back on adb: the plugged-in notice names Settings.
                ask(f"Plug {SERIAL} back in (waiting up to {MANUAL_WAIT} s).")
                wait_back_on_adb(SERIAL)
                calls, secs = wait_until(f"Notify {plugged!r}", 15, lambda: [
                    c for c in mon.calls()
                    if c["member"] == "Notify" and c["summary"] == plugged], interval=0.2)
                body = calls[-1]["body"]
                note(f"Notify {plugged!r} {secs:.1f} s after the phone came back: {body!r}")
                check("Settings" in body, f"the plugged-in notice doesn't name Settings: {body!r}")
                check("connect" in calls[-1]["actions"][::2],
                      f"no `connect` action: {calls[-1]['actions']}")
                # 3. Sahaj clicks Connect: the click carries the app.
                ask(f"Click Connect on {plugged!r} (waiting up to {MANUAL_WAIT} s).")
                line, secs = wait_journal(
                    r'Connect clicked.*open=Some\(\("com\.android\.settings", 0\)\)',
                    since, MANUAL_WAIT)
                note(f"journal: {line} ({secs:.1f} s)")
                # 4. Ready, and Settings opens once.
                _, secs = wait_ready(20)
                note(f"ready {secs:.1f} s after the click")
                want = f"resourceClass={app_id_of(SETTINGS)} "
                lines, secs = wait_until(
                    "the Settings window", 20,
                    lambda: [l for l in kwin_on(SETTINGS, DESCRIBE, "lantern_describe")
                             if l.startswith(want)])
                note(f"{lines[0]} ({secs:.1f} s after ready)")
                time.sleep(10)
                wins = settings_windows()
                check(len(wins) == 1, f"{len(wins)} Settings windows after 10 s: {wins}")
                close_settings()
                note("Settings closed through KWin")
                ok = True
            finally:
                with cleanup_block():
                    steps = [("close Settings", close_settings),
                             ("restore settings.toml", restore_file)]
                    if entered:
                        steps.append(("restore lanternd's environment",
                                      lambda: env.__exit__(None if ok else Fail, None, None)))
                    if not ok:
                        steps.append(("lantern connect", lambda: lantern_connect_when_up()))
                    steps.append(("lanternd ready", lambda: wait_ready(20)))
                    cleanup(ok, *steps)

    def notices_close_on_quit(self):
        """Item 34 (automatic, single phone): with the phone disconnected in Lantern, `lantern
        open --phone SERIAL com.android.settings` exits 1 and lanternd shows "Connect your
        <phone>"; `systemctl restart` of lanternd closes it: within 5 s the monitor logs a
        CloseNotification with the id the server returned for that Notify."""
        summary = f"Connect your {device_name()}"
        ok = False
        try:
            with NotifyMonitor("34") as mon:
                # 1. Disconnected in Lantern.
                note(f"lantern disconnect {SERIAL}: {lantern_cmd('disconnect', SERIAL)}")
                wait_until("phone restored", 5, lambda: restored(phone_state()), interval=0.2)
                # 2. The open is refused and offered.
                before = len(mon.calls())
                r = subprocess.run([LANTERN, "open", "--phone", SERIAL, SETTINGS],
                                   capture_output=True, text=True, timeout=5)
                note(f"lantern open --phone {SERIAL} {SETTINGS}: exit {r.returncode}")
                check(r.returncode == 1, f"lantern open exited {r.returncode}, want 1")
                calls, secs = wait_until(f"Notify {summary!r} and its id", 5, lambda: [
                    c for c in mon.calls()[before:]
                    if c["member"] == "Notify" and c["summary"] == summary
                    and c["id"] is not None], interval=0.2)
                nid = calls[-1]["id"]
                note(f"Notify {summary!r} id {nid} {secs:.1f} s after the open")
                # 3. lanternd stops (and starts again).
                t0 = time.monotonic()
                systemctl("restart", UNIT)
                note(f"lanternd restarted in {time.monotonic() - t0:.1f} s")
                # 4. Its notice was closed.
                _, secs = wait_until(f"CloseNotification {nid}", 5, lambda: [
                    c for c in mon.calls()
                    if c["member"] == "CloseNotification" and c["id"] == nid], interval=0.2)
                note(f"CloseNotification {nid} seen {time.monotonic() - t0:.1f} s after the "
                     "restart began")
            ok = True
        finally:
            with cleanup_block():
                # 5. Connected again, lanternd ready.
                cleanup(ok, ("lantern connect", lambda: lantern_connect_when_up()),
                        ("lanternd ready", lambda: wait_ready(20)))

    def adb_found_without_path(self):
        """Item 35 (automatic, SERIAL): lanternd started with the early boot PATH (no
        `~/.local/bin`) still finds `~/.local/bin/adb`, logs where, and never fails to start
        `adb track-devices`. lanternd's PATH is put back (or unset) and it restarts at the end."""
        problem = adb_without_path_problem(os.path.exists, str(Path.home()))
        check(problem is None, f"can't test: {problem}")
        t0 = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
        with manager_env(set={"PATH": "/usr/bin:/bin"}):
            st, secs = wait_ready(30)
            note(f"lanternd ready on {st['serial']} {secs:.1f} s after the restart")
            line, secs = wait_journal(r"adb found.*\.local/bin/adb", t0, 10)
            note(f"journal: {line}")
            text = sh("journalctl", "--user", "-u", UNIT, "--since", t0, "--no-pager", "-o",
                      "cat", timeout=30)
            check(not adb_start_failed(text),
                  "journal since the restart has 'failed to start adb track-devices'")
        wait_ready(30)

    def poisoned_ime_original_heals(self):
        """Item 36 (automatic, SERIAL): a phone left with the Lantern keyboard enabled (an older
        session that died unrestored, field finding 2) never gets it back as a restore target.
        The session's journal holds originals without it, and a list changed mid-session that
        still holds it loses only that entry at the restore. Any leftover is disabled in
        cleanup (and reported)."""
        base = baseline()  # 1. the originals, read with lanternd stopped
        note(f"originals: stay_on={base['stay_on']} ime={base['ime']} imes={base['imes']}")
        ok = False
        try:
            note(f"lantern disconnect {SERIAL}: {lantern_cmd('disconnect', SERIAL)}")
            wait_until("phone restored", 20, lambda: restored(phone_state()), interval=0.5)
            # 2. Poison: the Lantern keyboard enabled with no session.
            note(f"ime enable: {adb('shell', 'ime', 'enable', LANTERN_IME).strip()}")
            imes = phone_state()["imes"]
            check(LANTERN_IME in enabled_components(imes),
                  f"the Lantern keyboard is not enabled after `ime enable`: {imes}")
            # 3. A session starts over the poisoned list.
            note(f"lantern connect {SERIAL}: {lantern_cmd('connect', SERIAL)}")
            wait_ready(20)
            # 4. Its journal's originals are clean.
            text = adb("shell", f"cat {JOURNAL}")
            enabled = journal_entry(text, "secure", "enabled_input_methods")
            ime = journal_entry(text, "secure", "default_input_method")
            note(f"journal: enabled={enabled} ime={ime}")
            check(enabled is not None and ime is not None, f"journal lacks a keyboard entry: {text}")
            check(LANTERN_IME not in enabled_components(enabled["orig"]),
                  f"journaled enabled_input_methods original holds the Lantern keyboard: {enabled}")
            check(ime["orig"] == base["ime"],
                  f"journaled default_input_method original {ime['orig']}, want {base['ime']}")
            # 5. Mid-session: the same entries in another order (a changed list).
            changed = lantern_first(base["imes"])
            adb("shell", f"settings put secure enabled_input_methods {shlex.quote(changed)}")
            note(f"enabled_input_methods set to {changed}")
            # 6. The restore strips the Lantern keyboard from the changed list.
            note(f"lantern disconnect {SERIAL}: {lantern_cmd('disconnect', SERIAL)}")
            st, secs = wait_until("phone restored", 20,
                                  lambda: restored(s := phone_state()) and s, interval=0.5)
            note(f"restored {secs:.1f} s after disconnect: imes={st['imes']} ime={st['ime']}")
            ok = True
        finally:
            with cleanup_block():
                def heal():
                    st = phone_state()
                    if st["journal"] or st["helper_pids"]:
                        return  # a session owns the keyboard; its restore applies
                    if LANTERN_IME in enabled_components(st["imes"]):
                        adb("shell", "ime", "disable", LANTERN_IME)
                        raise Fail(f"the Lantern keyboard was still enabled with no session "
                                   f"({st['imes']}); disabled it")
                # 7. No leftover, then connected again.
                cleanup(ok, ("no Lantern keyboard left enabled", heal),
                        ("lantern connect", lambda: lantern_connect_when_up()),
                        ("lanternd ready", lambda: wait_ready(20)))

    def keyboard_change_is_logged(self):
        """Item 37 (automatic, SERIAL): another keyboard selected mid-session is logged by the
        helper (`keyboard: default_input_method is <id>, not the Lantern keyboard`) once a
        window sends ime frames. The Lantern keyboard is selected again before the session
        ends, so its restore applies."""
        base = baseline()
        wait_ready(15)
        t0 = phone_now()
        ok = False
        w = None
        try:
            # 2. Another keyboard (the phone's own) mid-session.
            note(f"ime set {base['ime']}: {adb('shell', 'ime', 'set', base['ime']).strip()}")
            # 3. A window sends ime frames.
            test_activity(True)
            wait_until("test screen in the launcher", 5, test_activity_listed, interval=0.2)
            w = Window(COMPANION, "keyboard-change", debug_input="focus;text:k")
            # 4. The helper notices within 15 s.
            want = f"keyboard: default_input_method is {base['ime']}, not the Lantern keyboard"
            _, secs = wait_until(f"helper logs {want!r}", 15, lambda: [
                m for _, m in logcat_since(t0, ["lantern"]) if m == want], interval=1)
            note(f"helper: {want!r} within {secs:.1f} s")
            ok = True
        finally:
            with cleanup_block():
                # 5. The Lantern keyboard first, only while a session owns it (so the end-of-session
                #    restore applies), then the window, the test screen and lanternd ready.
                cleanup(ok, ("select the Lantern keyboard",
                             lambda: reselect_lantern_ime(base["ime"])),
                        ("close the window", lambda: w and w.kill()),
                        ("disable the test screen", lambda: test_activity(False)),
                        ("lanternd ready", lambda: wait_ready(15)))

    def notification_access_granted(self):
        """Item 38 (automatic, SERIAL): with `notifications` on, the companion's listener is
        granted (listed, recorded `notif_access`, status `notifications` ready). With it off,
        the next connection takes the access back: the list loses exactly Lantern's entry, the
        other apps' entries byte-identical and in order, the record says false and status says
        why. Cleanup puts settings.toml back and reconnects, which grants it again; each of its
        steps is guarded, Connect runs whatever happened before it (his per-phone choice), and
        the item fails naming anything that could not be put back."""
        # The phone's own values first, before anything is disconnected (a later read could
        # take a broken restore as the baseline).
        baseline()
        # 1. Granted.
        wait_ready(15)
        before = notif_listeners()
        check(notif_listed(before), "the companion's listener is not in "
                                    "enabled_notification_listeners")
        others = without_listener(before)
        check(device_record().get("notif_access") is True,
              f"record notif_access {device_record().get('notif_access')!r}, want true")
        notifs, secs = wait_until("status notifications ready", 10, lambda: (
            n := phone_status().get("notifications") or {}).get("state") == "ready" and n)
        note(f"granted; status notifications ready within {secs:.1f} s; "
             f"{len(_listener_entries(before))} listeners")
        path = settings_file()
        saved_file = path.read_bytes() if path.exists() else None
        note(f"{path}: " + (f"saved ({len(saved_file)} bytes)" if saved_file is not None
                            else "absent"))

        def restore_file():
            if saved_file is None:
                path.unlink(missing_ok=True)
                note(f"removed {path} (it was absent)")
            else:
                path.write_bytes(saved_file)
                note(f"restored {path}")

        def disconnect():
            lantern_cmd("disconnect", SERIAL)
            wait_until("phone restored after disconnect", 20,
                       lambda: restored(phone_state()), interval=0.2)

        def connect():
            lantern_cmd("connect", SERIAL)
            wait_ready(30)

        def granted_again():
            wait_until("listener granted again", 15, lambda: notif_listed(notif_listeners()),
                       interval=0.5)

        def recorded_again():
            got = device_record().get("notif_access")
            check(got is True, f"record notif_access {got!r} after the reconnect, want true")

        def others_kept():
            now = without_listener(notif_listeners())
            check(same_list(now, others), "the other apps' listeners differ from the start "
                  f"(count {len(_listener_entries(now))}, want "
                  f"{len(_listener_entries(others))})")

        ok = False
        try:
            # 2. Off, then a new connection.
            edit_settings(saved_file, "notifications", "false")
            time.sleep(3)  # lanternd's settings poll (2 s) sees it before the next start
            disconnect()
            connect()
            # 3. Taken back: exactly Lantern's entry gone.
            after = notif_listeners()
            check(not notif_listed(after), "the companion's listener is still listed with "
                                           "notifications off")
            check(same_list(after, others),
                  "the other apps' listeners changed (count "
                  f"{len(_listener_entries(after))}, want "
                  f"{len(_listener_entries(others))})")
            check(device_record().get("notif_access") is False,
                  f"record notif_access {device_record().get('notif_access')!r}, want false")
            want = {"state": "unavailable", "msg": "notifications off in Lantern settings"}
            st, _ = wait_until("status notifications off", 10,
                               lambda: (n := phone_status().get("notifications")) == want and n)
            note(f"taken back; status {json.dumps(st)}")
            ok = True
        finally:
            with cleanup_block():
                # 4. The file first, then a new connection, which grants it again. Connect is its
                # own step, so it runs even when the disconnect or its wait failed.
                errors = cleanup(ok, ("restore settings.toml", restore_file),
                                 ("settings poll", lambda: time.sleep(3)),
                                 ("disconnect", disconnect),
                                 (f"{SERIAL} connected", lambda: (
                                     lantern_connect_when_up(SERIAL), wait_ready(30))),
                                 ("notification access granted again", granted_again),
                                 ("record notif_access true again", recorded_again),
                                 ("other apps' listeners as at the start", others_kept))
                failed = sys.exc_info()[1]
                if errors and failed is not None:
                    raise Fail(f"{failed}; and not restored: {'; '.join(errors)}")

    def remove_takes_access_back(self):
        """Item 39 (automatic, EXPLICIT: only with `--only 39`): undo-setup takes the
        notification access back before it uninstalls the companion, and leaves every other
        listener as it was; connecting again sets the phone up and grants it again. Refuses
        before any change unless SERIAL is attached and, once lanternd has settled after the
        run's setup restart, served `ready`; and again right before undo-setup, unless SERIAL is
        still attached: undo-setup with the phone absent would still remove its menu entries and
        switch its record off."""
        # 0. Guard, before anything is changed.
        state = adb_state()
        check(state == "device", f"{SERIAL} is {state or 'not attached'} in adb devices; "
                                 "item 39 needs it attached (nothing was changed)")
        try:
            settle(SERIAL)
        except Fail as e:
            raise Fail(f"{e}; item 39 needs {SERIAL} served ready (nothing was changed)")
        served = phone_status().get("state")
        check(served == "ready", f"lanternd serves {SERIAL} as {served!r}, not ready; item 39 "
                                 "needs it ready (nothing was changed)")
        # 1. Granted now.
        before = notif_listeners()
        check(notif_listed(before), "the companion's listener is not granted before the undo")
        ok = False
        try:
            # 2. Undo with lanternd stopped; the phone checked again right before it.
            systemctl("stop", UNIT)
            state = adb_state()
            check(state == "device", f"{SERIAL} is {state or 'not attached'} in adb devices "
                                     "after lanternd stopped; undo-setup not run")
            rc, out = undo_setup(SERIAL)
            for line in out.splitlines():
                note(f"undo-setup: {line}")
            check(rc == 0, f"lantern undo-setup exited {rc}")
            check("notifications: access removed" in out.splitlines(),
                  "undo-setup did not say 'notifications: access removed'")
            check("companion: uninstalled" in out.splitlines(),
                  "undo-setup did not say 'companion: uninstalled'")
            after = notif_listeners()
            check(same_list(after, without_listener(before)),
                  "undo-setup changed other listeners (count "
                  f"{len(_listener_entries(after))}, want "
                  f"{len(_listener_entries(without_listener(before)))})")
            # 3. Set up again: lanternd started, SERIAL connected (undo switched it off).
            systemctl("start", UNIT)
            note(f"lantern connect {SERIAL}: {lantern_connect_when_up(SERIAL)}")
            _, secs = wait_ready(90)
            note(f"ready {secs:.1f} s after connect (companion reinstalled)")
            wait_until("listener granted again", 15, lambda: notif_listed(notif_listeners()),
                       interval=0.5)
            ok = True
        finally:
            with cleanup_block():
                cleanup(ok, ("lanternd running", lambda: systemctl("is-active", UNIT,
                                                                     check_rc=False).strip()
                             == "active" or systemctl("start", UNIT)),
                        (f"{SERIAL} connected", lambda: lantern_connect_when_up(SERIAL)),
                        ("lanternd ready", lambda: wait_ready(90)))


    # --- Plan 6: phone notifications -------------------------------------------------------

    def _notif_setup(self, companion_timeout=30, interval=0.3):
        """The companion ready on the current link (every new link resets the test screen, and
        it comes up after the session's `ready`), then the test screen enabled and
        POST_NOTIFICATIONS granted (original recorded), then the companion's menu entry (the
        notification's desktop-entry) waited for, and the test screen checked still enabled."""
        _, secs = wait_until("companion ready on the current link", companion_timeout,
                             lambda: (s := status()).get("serial") == SERIAL
                             and s.get("companion") == "ready", interval=interval)
        note(f"companion ready ({secs:.1f} s)")
        test_activity(True)
        post_permission()
        _, secs = wait_until(f"menu entry for {COMPANION}", 60,
                             lambda: entry_for(SERIAL, COMPANION), interval=1)
        note(f"{COMPANION} has its menu entry ({secs:.1f} s)")
        check(test_activity_listed(), "the test screen was disabled again after it was enabled "
                                      "(a new companion link resets it); run the item again")

    def phone_notification_shows(self):
        """Item 40 (automatic, real session bus, SERIAL): a synthetic notification posted on the
        phone shows as a KDE notification (summary = its title, body = its text escaped, hints
        desktop-entry and x-kde-origin-name, one action `default`/Open), an update replaces the
        same id, a cancel on the phone closes it, it is held back while its app's window has the
        focus, and `notifications = false` closes what is shown and shows nothing more. The
        monitor keeps only the run's marked blocks and text-free ones."""
        real_bus_only(40)
        wait_ready(15)
        path = settings_file()
        saved_file = path.read_bytes() if path.exists() else None
        note(f"{path}: " + (f"saved ({len(saved_file)} bytes)" if saved_file is not None
                            else "absent"))
        w = None
        ok = False

        def restore_file():
            if saved_file is None:
                path.unlink(missing_ok=True)
            else:
                path.write_bytes(saved_file)
            note(f"settings.toml as before ({'absent' if saved_file is None else 'restored'})")

        try:
            self._notif_setup()
            app_id, name = app_id_of(COMPANION), device_name()
            with NotifyWatch(MARK_PREFIX, "40") as mon:
                # 2. Shown with the app's identity.
                m1 = new_marker()
                title, text = synthetic(m1)
                test_notify("post", 1, title, text, m1)
                n1 = wait_notify(mon, title, 10)
                check(n1["body"] == markup_escaped(text), "the body is not the escaped text")
                check(n1["hints"].get("desktop-entry") == app_id,
                      f"desktop-entry {n1['hints'].get('desktop-entry')!r}, want {app_id!r}")
                check(n1["hints"].get("x-kde-origin-name") == name,
                      f"x-kde-origin-name {n1['hints'].get('x-kde-origin-name')!r}, want {name!r}")
                check(n1["actions"] == ["default", "Open"], f"actions {n1['actions']}")
                # 3. An update replaces the same id.
                m1b = new_marker()
                test_notify("post", 1, title, synthetic(m1b)[1], m1b)
                upd = wait_notify(mon, title, 10, body_has=m1b)
                check(upd["replaces"] == n1["id"] and upd["id"] == n1["id"],
                      f"the update replaced {upd['replaces']} as {upd['id']}, want {n1['id']}")
                # 4. Cancelled on the phone: closed here.
                test_notify("cancel", 1)
                wait_closed(mon, n1["id"], 5)
                # 5. Its window has the focus: held back; closed: shown again.
                w = Window(COMPANION, "notif-focus", debug_input="focus")
                wait_until("the companion's window open", 15,
                           lambda: companion_windows(status()), interval=0.3)
                time.sleep(1)  # the window's `focus` debug step has run
                m2 = new_marker()
                test_notify("post", 2, *synthetic(m2), m2)
                assert_no_notify(mon, m2, 5)
                note("held back while its window has the focus")
                w.kill()
                wait_until("the companion's window gone", 15,
                           lambda: not companion_windows(status()), interval=0.3)
                m3 = new_marker()
                title3, text3 = synthetic(m3)
                test_notify("post", 3, title3, text3, m3)
                n3 = wait_notify(mon, title3, 10)
                # id 3 went the same path after id 2: id 2 was held back, not just slow.
                never_notified(mon, m2, "by the time id 3 was shown")
                # 6. Switched off: what is shown closes, nothing more shows.
                edit_settings(saved_file, "notifications", "false")
                wait_closed(mon, n3["id"], 5)
                m4 = new_marker()
                test_notify("post", 4, *synthetic(m4), m4)
                assert_no_notify(mon, m4, 5)
                never_notified(mon, m4, "at the end of the item")
                note("notifications off: closed and none shown")
            ok = True
        finally:
            with cleanup_block():
                # 7. His settings first, then the window, the cancels (the test screen must still be
                # enabled for them), then the test screen. The permission stays granted.
                cleanup(ok, *notif_cleanup_steps(
                    restore=[("restore settings.toml", restore_file)],
                    windows=[("close the window", lambda: w and w.kill())],
                    ids=[1, 2, 3, 4], cancel=lambda i: test_notify("cancel", i),
                    screen_off=lambda: test_activity(False)))

    def notification_click_opens_its_app(self):
        """Item 41 (automatic, real session bus, test seam): lanternd runs with
        LANTERN_TEST_NOTIF_ANY_SENDER=1, so the suite clicks with `busctl emit ActionInvoked`.
        With no window open, a click opens the companion's window on SERIAL and fires the
        notification's own intent there (TestActivity logs `notif=<marker> display=<d>` with d a
        Lantern display, not 0); the companion cancels it and the KDE notification closes. A
        second click with that window open (minimized, so it holds no focus) fires on the same
        display and opens no second window."""
        real_bus_only(41)
        ok = False
        try:
            with manager_env(set={ANY_SENDER: "1"}):
                wait_ready(30)
                # Every new link resets the test screen: enable it only after the restart.
                try:
                    self._notif_setup()
                    with NotifyWatch(MARK_PREFIX, "41") as mon:
                        check(not companion_windows(status()), "a companion window is open")
                        # 2. No window: click.
                        since = phone_now()
                        m1 = new_marker()
                        title1, text1 = synthetic(m1)
                        test_notify("post", 5, title1, text1, m1)
                        n1 = wait_notify(mon, title1, 10)
                        click_action(n1["id"])
                        # 3. The window opens and the intent fires on its display.
                        wait_until("the companion's window open", 15,
                                   lambda: companion_windows(status()), interval=0.3)
                        ds, secs = wait_until(f"notif={m1} in logcat", 15,
                                              lambda: notif_markers(since, m1), interval=0.5)
                        d = ds[0]
                        note(f"notif={m1} display={d} {secs:.1f} s after the click")
                        check(d != "0" and d in display_ids(),
                              f"the intent fired on display {d}, not a Lantern display")
                        wait_closed(mon, n1["id"], 5)
                        # 4. The window open but minimized (no focus): same display, one window.
                        kwin_on(COMPANION, MINIMIZE, "lantern_minimize")
                        m2 = new_marker()
                        title2, text2 = synthetic(m2)
                        test_notify("post", 6, title2, text2, m2)
                        n2 = wait_notify(mon, title2, 10)
                        click_action(n2["id"])
                        ds2, _ = wait_until(f"notif={m2} in logcat", 15,
                                            lambda: notif_markers(since, m2), interval=0.5)
                        d2 = ds2[0]
                        check(d2 == d, f"the second click fired on display {d2}, not {d}")
                        wins = companion_windows(status())
                        check(len(wins) == 1, f"{len(wins)} companion windows, want 1")
                        note(f"second click: display {d2}, still one window")
                    ok = True
                finally:
                    with cleanup_block():
                        # 5. The window, the cancels (test screen still enabled), the test screen.
                        def close_window():
                            if companion_windows(status()):
                                kwin_on(COMPANION, CLOSE, "lantern_close")
                                wait_until("the companion's window gone", 15,
                                           lambda: not companion_windows(status()), interval=0.3)
                        cleanup(ok, *notif_cleanup_steps(
                            restore=[], windows=[("close the window", close_window)], ids=[5, 6],
                            cancel=lambda i: test_notify("cancel", i),
                            screen_off=lambda: test_activity(False)))
        finally:
            with cleanup_block():
                # manager_env's exit put the environment back and restarted lanternd.
                cleanup(ok, ("lanternd ready", lambda: wait_ready(30)))

    def notification_real_click(self):
        """Item 42 (manual, real desktop): Sahaj clicks a real KDE notification. A: its click
        reaches lanternd (journal `phone notification clicked … token=<bool>`), fires on the
        phone (`notif=<MA>`) and leaves the companion's window active. B: its popup expires into
        the history and is clicked there; the `NotificationClosed` reasons before the click and
        whether `notif=<MB>` arrives are printed as observations, not asserted. Refused up front
        on a locked desktop or with Do Not Disturb on (no popup would show)."""
        real_bus_only(42)
        check(MANUAL_RUN, "item 42 needs Sahaj to click: run it with --manual")
        check(not desktop_locked(), "item 42: the Plasma session is locked, so no notification "
                                    "popup shows; unlock it first")
        dnd = do_not_disturb()
        check(dnd is not True, "item 42: Do Not Disturb is on, so no notification popup shows; "
                               "switch it off first")
        if dnd is None:
            note("Do Not Disturb: unreadable, not checked")
        wait_ready(15)
        ok = False
        try:
            self._notif_setup()
            with NotifyWatch(MARK_PREFIX, "42") as mon:
                since = phone_now()
                journal_since = datetime.now().strftime("%Y-%m-%d %H:%M:%S")

                def clicks():
                    out = []
                    for line in sh("journalctl", "--user", "-u", UNIT, "--since", journal_since,
                                   "--no-pager", "-o", "cat").splitlines():
                        line = ANSI.sub("", line)
                        if "phone notification clicked" in line:
                            pkg = re.search(r'pkg="?([\w.]+)"?', line)
                            token = re.search(r"token=(true|false)", line)
                            out.append((pkg.group(1) if pkg else "?",
                                        token.group(1) if token else "?"))
                    return out

                # A: clicked at once.
                ma = new_marker()
                title_a, text_a = synthetic(ma, item=42)
                test_notify("post", 7, title_a, text_a, ma)
                na = wait_notify(mon, title_a, 10)
                ask(f"Click the notification '{title_a}' now, once: in its popup or, if the popup "
                    f"has gone, in the notification history (bell in the tray). Leave the earlier "
                    f"'Lantern test …' ones alone (waiting up to {MANUAL_WAIT} s).")
                ds, secs = wait_until(
                    f"the click on '{title_a}' and notif={ma} in logcat", MANUAL_WAIT,
                    lambda: real_click_check(mon.signals(), na["id"], clicks,
                                             lambda: notif_markers(since, ma)), interval=1)
                d = ds[0]
                note(f"A clicked and fired on display {d} {secs:.1f} s after it was shown")
                before, after = close_reasons(mon.signals(), na["id"])
                note(f"A's close reasons: before the click {before}, after it {after} (recorded)")
                wait_active(app_id_of(COMPANION))
                mine = [c for c in clicks() if c[0] == COMPANION]
                check(mine, "no 'phone notification clicked' line in lanternd's journal")
                note(f"journal: click carried a token: {mine[-1][1]}")
                # A's click focused its window, which would hold B back (the focus rule).
                kwin_on(COMPANION, CLOSE, "lantern_close")
                wait_until("the companion's window gone", 30,
                           lambda: not companion_windows(status()), interval=0.3)
                # B: from the history, observed only.
                mb = new_marker()
                title_b, text_b = synthetic(mb, item=42)
                test_notify("post", 8, title_b, text_b, mb)
                nb = wait_notify(mon, title_b, 10)
                ask(f"Let '{title_b}' close by itself, then click it in the notification "
                    f"history (bell in the tray) (waiting up to {HISTORY_WAIT} s).")
                clicked_at = []

                def b_observed():
                    signals = mon.signals()
                    if click_seen(signals, nb["id"]) == "clicked" and not clicked_at:
                        clicked_at.append(time.monotonic())
                    return history_observation(
                        signals, nb["id"], fired=bool(notif_markers(since, mb)),
                        since_click=time.monotonic() - clicked_at[0] if clicked_at else None)
                try:
                    seen, secs = wait_until(f"an observation of '{title_b}'", HISTORY_WAIT,
                                            b_observed, interval=1)
                    note(f"observation: B {seen} ({secs:.1f} s)")
                except Fail:
                    note(f"observation: B neither clicked nor dismissed within {HISTORY_WAIT} s")
                before, after = close_reasons(mon.signals(), nb["id"])
                note(f"observation: B's close reasons before the click {before}, after it {after}")
            ok = True
        finally:
            with cleanup_block():
                def close_window():
                    if companion_windows(status()):
                        kwin_on(COMPANION, CLOSE, "lantern_close")
                cleanup(ok, *notif_cleanup_steps(
                    restore=[], windows=[("close the window", close_window)], ids=[7, 8],
                    cancel=lambda i: test_notify("cancel", i),
                    screen_off=lambda: test_activity(False)))

    def saved_pin_unlocks(self):
        """Item 43 (manual, the PIN-locked Motorola only, real session bus and desktop): the
        saved PIN. Refused before any change with --nested, without --manual, on a locked
        desktop, with Do Not Disturb on, for any other phone, with the phone locked (or its lock
        state unreadable), with "Remember <phone>'s PIN" already on, with clipboard sync off,
        with no default wallet, KDE Wallet locked or unreadable (the collection resolved through
        `ReadAlias("default")`, its `Locked` read before any search) or with an item already
        saved for the phone. 1: the row is switched on (toggle and the record's `remember_pin`).
        2: locked, a PC copy, "Unlock your <phone>"; Sahaj types the PIN once; the journal's
        `saved PIN: stored` and one item in the wallet. 3 (the wallet read again first): locked
        again, a PC copy: `saved PIN: handed to the session`, unlocked, `unlock result ok=true`
        and `saved PIN: unlocked the phone`, no `forgetting it`, the copy on the phone, and no
        unlock notice from the lock to the result (checked after a quiet wait). 4 (the wallet
        read again first): locked, no attempt in flight just before the restart, lanternd
        restarted: the same lines within 20 s of ready, and no unlock notice. Cleanup: the PC
        clipboard first, then the row off (the tray read again, bounded), `saved PIN:
        forgotten`, no item left, the record's keys as found; the final cleanup switches the row
        off too if the item could not. The wallet is read only through `ReadAlias`, `Locked` and
        `SearchItems` (paths); no secret, no monitor of it."""
        global REMEMBER_ON, REMEMBER_ID
        real_bus_only(43)
        check(MANUAL_RUN, "item 43 needs Sahaj to type the PIN once: run it with --manual")
        check(not desktop_locked(), "item 43: the Plasma session is locked, so no notification "
                                    "popup shows; unlock it first")
        dnd = do_not_disturb()
        check(dnd is not True, "item 43: Do Not Disturb is on, so no notification popup shows; "
                               "switch it off first")
        if dnd is None:
            note("Do Not Disturb: unreadable, not checked")
        check(SERIAL == "ZD222LMDFV",
              f"item 43 needs the PIN-locked Motorola: LANTERN_SERIAL=ZD222LMDFV (got {SERIAL})")
        settle()
        wait_ready(15)
        phone = device_locked()
        check(phone is not True, "item 43: the Motorola is locked: unlock it first")
        check(phone is False, "item 43: the Motorola's lock state is unreadable (dumpsys trust)")
        name = phone_label()
        note(f"phone name: {name}")
        tray = tray_name()
        (row, menu), _ = wait_until(f"a checkmark row {name!r}", 15,
                                    lambda: tray_phone_row(tray, name))
        remember = remember_row(menu, row, name)
        check(remember is not None, f"no \"Remember {name}'s PIN\" row ({row + 3}): {menu}")
        check(remember[1] == 0, f"switch \"Remember {name}'s PIN\" off first (it is on)")
        try:
            sync = clipboard_sync_from(settings_file().read_text(errors="replace"))
        except OSError:
            sync = True
        check(sync, "item 43: clipboard_sync is off in settings.toml; steps 2 and 3 start their "
                    "lock stretch with a PC copy")
        wallet_open()
        check(wallet_count() == 0, f"a saved PIN for {SERIAL} is already in KDE Wallet: switch "
                                   f"the row on and off once, or delete it in KDE Wallet Manager")
        # The record's keys as found (C10): the end check compares with these.
        owed_before = bool(device_record().get("pin_rejected"))

        def lock():
            adb("shell", "input", "keyevent", "KEYCODE_SLEEP")
            _, secs = wait_until("deviceLocked=1", 15, lambda: device_locked() is True,
                                 interval=0.3)
            note(f"phone locked {secs:.1f} s after KEYCODE_SLEEP")

        monitor = None
        saved = None
        tag = f"lantern-savedpin-{os.getpid()}{int(time.time()) % 100000}"

        def unlock_notices(before):
            return [s for s, _ in monitor.notifies()[before:] if s.startswith(UNLOCK_NOTICES)]

        def credited(since, within):
            """The saved attempt since `since` unlocked the phone and was credited, nothing
            forgot it, and (after a quiet wait) no unlock notice came."""
            wait_journal(r"saved PIN: handed to the session", since, within)
            wait_until("deviceLocked=0 after the saved PIN", within,
                       lambda: device_locked() is False, interval=0.3)
            wait_journal(unlock_ok_pattern(SERIAL), since, 15)
            note("journal: unlock result ok=true")
            wait_journal(r"saved PIN: unlocked the phone", since, 15)
            note("journal: saved PIN: unlocked the phone")
            time.sleep(QUIET)
            forgot = [l for l in journal_lines(since) if "forgetting it" in l]
            check(not forgot, "the saved PIN was forgotten (journal: saved PIN: … forgetting it)")

        ok = False
        try:
            # Lantern's own notices only (NotifyMonitor keeps no other app's).
            monitor = NotifyMonitor("43").__enter__()
            text = klipper("getClipboardContents")
            saved = text[:-1] if text.endswith("\n") else text
            note(f"saved the PC clipboard text ({len(saved)} chars)")
            # 1. The row on.
            REMEMBER_ON, REMEMBER_ID = name, remember[0]
            remember_click(tray, remember[0])
            wait_until(f"row {remember[0]} checked", 10,
                       lambda: (remember_row(tray_rows(tray), row, name) or (0, 0))[1] == 1)
            wait_until("remember_pin in the record", 10,
                       lambda: device_record().get("remember_pin") is True)
            note("Remember is on (row and record)")
            # 2. One typed PIN, saved.
            lock()
            since2 = journal_now()
            before = len(monitor.notifies())
            klipper("setClipboardContents", tag)
            want = f"Unlock your {name}"
            _, secs = wait_until(f"Notify {want!r}", 13, lambda: monitor.matching(want, before),
                                 interval=0.2)
            note(f"Notify {want!r} {secs:.1f} s after the copy")
            ask(f"Click 'Enter PIN…' in '{want}' (or, once its popup has gone, in the "
                f"notification history, or the tray's 'Unlock {name}…' row) and type the PIN "
                f"once (the dialog says 'Lantern will remember it'; waiting up to "
                f"{MANUAL_WAIT} s).")
            wait_until("deviceLocked=0 after the PIN", MANUAL_WAIT,
                       lambda: device_locked() is False, interval=0.5)
            got, _ = wait_journal(r"saved PIN: (not )?stored", since2, 15)
            if "not stored" in got:
                raise Abort("the wallet refused without a prompt: see the run sheet")
            note("journal: saved PIN: stored")
            check(wallet_count() == 1, "not exactly one item in KDE Wallet after the save")
            note("one item in KDE Wallet")
            # 3. Locked again: unlocked by the saved PIN, no notice.
            wallet_open()
            before3 = len(monitor.notifies())
            since3 = journal_now()
            lock()
            klipper("setClipboardContents", tag + "-3")
            credited(since3, 15)
            shown = unlock_notices(before3)
            check(not shown, f"unlock notices in step 3: {shown}")
            note("no unlock notice in step 3")
            _, since = self._test_window("saved-pin-paste", "tap:0.5,0.15;key:Ctrl+V;close", 40)
            texts = [m for _, m in logcat_since(since, ["LanternTest"])]
            check(f"text={tag}-3" in texts, "the PC copy made while locked is not on the phone")
            # 4. A restart while locked (G9).
            wallet_open()
            before4 = len(monitor.notifies())
            since4 = journal_now()
            lock()
            # Just before the restart: a restart now would cut an attempt (Decision 16).
            if attempt_in_flight(journal_lines(since3)):
                raise Abort("an automatic attempt is still in flight: a restart now forgets "
                            "the PIN by design (Decision 16)")
            systemctl("restart", UNIT)
            _, ready = wait_ready(20)
            note(f"lanternd restarted; ready {ready:.1f} s after")
            credited(since4, 20)
            shown = unlock_notices(before4)
            check(not shown, f"unlock notices after the restart: {shown}")
            note("no unlock notice after the restart")
            ok = True
        finally:
            with cleanup_block():
                def restore_clipboard():
                    if saved is not None:
                        klipper("setClipboardContents", saved)
                        note("restored the PC clipboard text")

                row_is_off = []

                def row_off():
                    since = journal_now()
                    if remember_off(name, remember[0]):
                        # An attempt in flight holds the delete until it ends (60 s at most).
                        wait_journal(forgotten_pattern(), since, 75)
                        note("journal: saved PIN: forgotten")
                    else:
                        note("the row is off")
                    row_is_off.append(True)

                def no_item():
                    global REMEMBER_ON
                    try:
                        n = wallet_count_if_open()
                    except Fail as e:
                        raise Fail(f"KDE Wallet unreadable ({e}): the final cleanup checks "
                                   "again") from None
                    check(n == 0, f"{n} item(s) in KDE Wallet after the row-off; the final "
                                  "cleanup checks again")
                    note("no item left in KDE Wallet")
                    if row_is_off:
                        REMEMBER_ON = None  # nothing for the final cleanup's backstop

                def record_as_found():
                    def found():
                        record = device_record()
                        return (not record.get("remember_pin")
                                and (owed_before or not record.get("pin_rejected")))
                    wait_until("the record's remember_pin and pin_rejected as found",
                               RECORD_WAIT, found)
                    note("the record's keys as found")

                def stop_monitor():
                    if monitor is not None:
                        monitor.__exit__(None, None, None)

                errors = cleanup(False, ("restore the PC clipboard", restore_clipboard),
                                 ("switch the row off", row_off),
                                 ("no item in KDE Wallet", no_item),
                                 ("the record's keys", record_as_found),
                                 ("stop the notification monitor", stop_monitor),
                                 ("disable the test screen", lambda: test_activity(False)))
                # What is left, if anything, is reported by the final cleanup's backstop
                # (after it has tried again), never from here.
                if ok and errors:
                    raise Fail("cleanup: " + "; ".join(errors))

    # --- Window audio: items 55-60 (each inside its AudioRig; see the module doc) -----------

    def window_sound_reaches_the_pc(self):
        """Item 55: the test app opened in a Lantern window plays a 1000 Hz tone (usage 2,
        amplitude 1600, 6 s): status says sound and mic `on` within 5 s, the phone lists two more
        audio mixes, the window's player is shown linked only to the test sink while the app plays
        at amplitude 0 (prove_sound_route: else FAIL at once, or REFUSED when it can't be shown),
        then lanternd runs exactly one `pw-cat --playback` (naming the window's node), the
        test sink's last full second is that tone (share >= 0.9), every `play` line is routed to
        the remote submix (dev=25); after the close the mixes are as before and no pw-cat child
        is left within 3 s; the phone's audio settings table is the same before, during and
        after."""
        with AudioRig(55) as rig:
            w = win = None
            ok = False
            try:
                audio_guard(55)
                keys = [audio_keys()]
                before = mixes_now(55)
                w, win = open_test_window(TEST_APP, "audio-55")
                wait_audio(win, "on", "on", AUDIO_ON_WAIT)
                wait_mixes(before + 2, MIX_WAIT, "the window's two audio rules")
                note(f"sound and mic on; {before} -> {before + 2} audio mixes")
                prove_sound_route(55, win, audio_tag(55) + "-route")
                tag = audio_tag(55)
                since = phone_now()
                rig.reader.clear()
                start_tone(TEST_APP, tag, play_hz=1000, amp=1600, secs=6, usage=2)
                wait_tone(since, tag, "the tone's 5th second", 15, lambda ev: played_secs(ev) >= 4)
                raw = rig.reader.last_second()
                check(raw is not None, "the test sink got less than a second of sound")
                share = tone_share(raw, 1000)
                note(f"test sink, last full second: 1000 Hz share {share:.3f}")
                check(share >= 0.9, f"the test sink's last second is not the app's 1000 Hz tone "
                                    f"(share {share:.3f} < 0.9)")
                keys.append(audio_keys())
                kids = pw_cat_children()
                plays = children_of(kids, "playback")
                check(len(plays) == 1 and children_of(plays, "playback", win) == plays,
                      f"lanternd runs {len(plays)} pw-cat --playback, want exactly one naming "
                      f"lantern-sound-{win}")
                events = wait_tone_done(since, tag, 6)
                plays_logged = [e for e in events if e.get("event") == "play"]
                devs = sorted({e.get("dev") for e in plays_logged})
                check(plays_logged and devs == [str(REMOTE_SUBMIX)],
                      f"the app's play lines are routed to {devs}, want only {REMOTE_SUBMIX}")
                note(f"{len(plays_logged)} play lines, all dev={REMOTE_SUBMIX}")
                close_test_window(w, win)
                w = None
                wait_mixes(before, CHILD_WAIT, "the window's rules gone after its close")
                no_children("no pw-cat child after the close", CHILD_WAIT)
                keys.append(audio_keys())
                changed = keys_changed(keys[0], keys[1]) + keys_changed(keys[0], keys[2])
                check(not changed, f"the phone's audio settings changed: {changed}")
                ok = True
            finally:
                with cleanup_block():
                    cleanup(ok, ("stop the test app", lambda: stop_tone(TEST_APP)),
                            ("close the test window", lambda: w and close_test_window(w, win)))

    def window_microphone_only_while_recording(self):
        """Item 56: before the app records, lanternd runs no `pw-cat --record` and status has no
        `recording`; while it records (source 7, MIC_REC_SECS, looking for 440 Hz) one `--record` child
        naming the window's mic node runs within 3 s, `--target` the test source and linked only
        from it (mic_routed: a link elsewhere ends the item at once), status says `recording: true` and `echo:
        "off"` (the source seam), `pw-link -l` shows the mic node fed only from the test source's
        ports and nothing named `monitor`, and at least 3 `rec` lines read the 440 Hz feed
        (share >= 0.9, dev=25); after the recording's end the child is gone within 3 s."""
        with AudioRig(56):
            w = win = None
            ok = False
            try:
                audio_guard(56)
                w, win = open_test_window(TEST_APP, "audio-56")
                wait_audio(win, "on", "on", AUDIO_ON_WAIT)
                check(not children_of(pw_cat_children(), "record"),
                      "a pw-cat --record runs before the app records")
                check("recording" not in window_audio(win),
                      "status says recording before the app records")
                tag = audio_tag(56)
                since = phone_now()
                start_tone(TEST_APP, tag, rec_src=7, find_hz=440, secs=MIC_REC_SECS)

                def capturing():
                    if not mic_routed(win):  # G1: linked elsewhere ends the item at once
                        return False
                    recs = children_of(pw_cat_children(), "record")
                    a = window_audio(win)
                    return (len(recs) == 1 and children_of(recs, "record", win) == recs
                            and a.get("recording") is True and a.get("echo") == "off")
                wait_until(f"one pw-cat --record naming lantern-mic-{win}, status recording "
                           "with echo off", CHILD_WAIT, capturing, interval=0.2)
                problems = mic_link_problems(pw_links(), win)
                check(not problems, "the PC microphone's links: " + "; ".join(problems))
                note(f"lantern-mic-{win} is fed only by {TEST_SOURCE}; no monitor port")
                events = wait_tone_done(since, tag, MIC_REC_SECS)
                recs = [e for e in events if e.get("event") == "rec"]
                fed = [e for e in recs if e.get("dev") == str(REMOTE_SUBMIX)
                       and float(e.get("share", "0") or 0) >= 0.9]
                note(f"{len(fed)} of {len(recs)} rec lines hear the 440 Hz feed on dev="
                     f"{REMOTE_SUBMIX}")
                check(len(fed) >= 3, f"{len(fed)} rec lines with share >= 0.9 and dev="
                                     f"{REMOTE_SUBMIX}, want at least 3")
                wait_until("the capture ends after the recording", CHILD_WAIT,
                           lambda: not children_of(pw_cat_children(), "record"), interval=0.2)
                ok = True
            finally:
                with cleanup_block():
                    cleanup(ok, ("stop the test app", lambda: stop_tone(TEST_APP)),
                            ("close the test window", lambda: w and close_test_window(w, win)))

    def window_audio_settings_off(self):
        """Item 57: while the app records (its capture shown fed only by the test source first,
        mic_routed), `pc_microphone = false` written to settings.toml ends the capture within
        about 7 s, two settings polls and 3 s (status mic: "PC microphone turned off in Lantern
        settings").
        Then, with `app_sound = false` and `pc_microphone = false`, a reopened window reads sound
        and mic `off` ("off in Lantern settings"), the phone lists no more audio mixes, and the
        app's playback (amplitude 0: nothing heard on the phone) is not routed to the remote
        submix, and the mixes are read again after that run's end (a late rule). With both keys
        put back the reopened window is `on`/`on`. settings.toml's bytes are recorded in the
        suite's state file before the first edit (a killed run is healed by the next preflight)
        and put back on every path (and again by the rig). (echo_cancel: host tests; under the source
        seam the canceller never starts.)"""
        with AudioRig(57) as rig:
            path, saved = settings_file(), rig.saved_settings
            w = win = None
            ok = False
            try:
                audio_guard(57)
                before = mixes_now(57)
                w, win = open_test_window(TEST_APP, "audio-57")
                wait_audio(win, "on", "on", AUDIO_ON_WAIT)
                tag = audio_tag(57)
                since = phone_now()
                start_tone(TEST_APP, tag, rec_src=7, find_hz=440, secs=10)
                wait_until("the capture runs, fed only by the test source", CHILD_WAIT,
                           lambda: mic_routed(win), interval=0.2)
                mic_off = {"pc_microphone": "false"}
                owe_settings(saved, settings_bytes(saved, mic_off))  # M7, N2: before the edit
                write_settings(saved, mic_off)
                wait_until("the capture ends after pc_microphone = false", MIC_OFF_WAIT,
                           lambda: not children_of(pw_cat_children(), "record"), interval=0.2)
                wait_until("status says the PC microphone was turned off", MIC_OFF_WAIT,
                           lambda: halves(window_audio(win))[1][1] == MIC_SETTING_OFF,
                           interval=0.2)
                note("pc_microphone = false: the capture ended, status says why")
                stop_tone(TEST_APP)
                close_test_window(w, win)
                w = None
                wait_mixes(before, CHILD_WAIT, "the window's rules gone after its close")
                both_off = {"app_sound": "false", "pc_microphone": "false"}
                owe_settings(saved, settings_bytes(saved, both_off))
                write_settings(saved, both_off)
                time.sleep(SETTINGS_APPLY)
                w, win = open_test_window(TEST_APP, "audio-57-off")
                wait_audio(win, "off", "off", AUDIO_ON_WAIT, msg=SOUND_OFF_MSG)
                n = mixes_now(57)
                check(n == before, f"the phone lists {n} audio mixes with both settings off, "
                                   f"want {before} (no rule)")
                tag = audio_tag(57) + "-off"
                since = phone_now()
                start_tone(TEST_APP, tag, play_hz=1000, amp=0, secs=3)
                events = wait_tone_done(since, tag, 3)
                devs = sorted({e.get("dev") for e in events if e.get("event") == "play"})
                check(devs and str(REMOTE_SUBMIX) not in devs,
                      f"with app_sound off the app's play lines are routed to {devs}, want none "
                      f"to {REMOTE_SUBMIX}")
                n = mixes_now(57)  # M5: again after the run's end (a late rule)
                check(n == before, f"the phone lists {n} audio mixes after the app played with "
                                   f"both settings off, want {before} (no rule)")
                note(f"both off: sound and mic off, no rule, playback on dev {devs}")
                close_test_window(w, win)
                w = None
                put_back_settings(path, saved)
                time.sleep(SETTINGS_APPLY)
                w, win = open_test_window(TEST_APP, "audio-57-on")
                wait_audio(win, "on", "on", AUDIO_ON_WAIT)
                note("both keys as before: a new window is on/on again")
                close_test_window(w, win)
                w = None
                ok = True
            finally:
                with cleanup_block():
                    def restore_settings():
                        put_back_settings(path, saved)
                        settings_paid()  # M7: only once the file is his again
                    cleanup(ok, ("restore settings.toml", restore_settings),
                            ("stop the test app", lambda: stop_tone(TEST_APP)),
                            ("close the test window", lambda: w and close_test_window(w, win)))

    def agent_window_gets_no_audio(self):
        """Item 58 (an agent item): the test app opened through `lantern mcp`'s open_app gets
        neither rule (status sound and mic `off`, "opened by an agent"; no more audio mixes);
        while the app records 3 s (amplitude 0 playback) lanternd starts no `pw-cat --record`:
        checked from the app's first `rec` line until its end, then once more. Closed through
        the agent's own cleanup."""
        with AudioRig(58):
            mcp = None
            wins = []
            ok = False
            try:
                audio_guard(58)
                before = mixes_now(58)
                mcp = McpClient("agent-58")
                mcp.start()
                win, reused = agent_open(mcp, TEST_APP, wins, "58")
                check(not reused, "open_app reused a test app window")
                wait_audio(win, "off", "off", AUDIO_ON_WAIT, msg=AGENT_AUDIO_MSG)
                n = mixes_now(58)
                check(n == before, f"the phone lists {n} audio mixes for an agent's window, want "
                                   f"{before} (no rule)")
                tag = audio_tag(58)
                since = phone_now()
                start_tone(TEST_APP, tag, play_hz=1000, amp=0, rec_src=7, secs=3)
                wait_tone(since, tag, "the app records", 15,
                          lambda ev: any(e.get("event") == "rec" for e in ev))

                def ended_without_capture():
                    abort_if(children_of(pw_cat_children(), "record"),
                             "a PC microphone capture started for an agent's window")
                    ev = tone_events(since, tag)
                    return done(ev)
                wait_until("the recording's end, with no capture", 3 + TONE_GRACE,
                           ended_without_capture, interval=0.3)
                check(not children_of(pw_cat_children(), "record"),
                      "a PC microphone capture started for an agent's window")
                note("an agent's window: no rule, no capture while the app recorded")
                ok = True
            finally:
                with cleanup_block():
                    cleanup(ok, ("stop the test app", lambda: stop_tone(TEST_APP)),
                            *agent_window_steps(lambda: mcp, wins))

    def helper_kill_leaves_no_audio_rule(self):
        """Item 59: once the window's player is shown linked only to the test sink (at amplitude 0,
        prove_sound_route), while the app plays 1000 Hz (30 s), the helper is killed (`kill -9`, the one
        pid its quoted pgrep lists, read before the window opens: two or none is REFUSED,
        nothing opened or killed; read again right before the kill, it must be the same pid).
        Within 2 s of the kill the phone lists the audio mixes it had before the window, then
        the app is stopped (its rule is gone: the rest would play on the phone), and within 3 s
        of the kill lanternd has no pw-cat child; the audio settings table is as before; then
        lanternd serves the phone again (its new session) before the cleanup."""
        with AudioRig(59):
            w = win = None
            ok = False
            try:
                audio_guard(59)
                pids = helper_main_pids()
                if len(pids) != 1:
                    raise Refused(f"item 59: {len(pids)} processes match the helper's command "
                                  "line, want exactly one; nothing opened or killed")
                keys = audio_keys()
                before = mixes_now(59)
                w, win = open_test_window(TEST_APP, "audio-59")
                wait_audio(win, "on", "on", AUDIO_ON_WAIT)
                wait_mixes(before + 2, MIX_WAIT, "the window's two audio rules")
                prove_sound_route(59, win, audio_tag(59) + "-route")
                tag = audio_tag(59)
                since = phone_now()
                start_tone(TEST_APP, tag, play_hz=1000, amp=1600, secs=30, usage=2)
                wait_tone(since, tag, "the tone plays", 15, lambda ev: played_secs(ev) >= 0)
                check(helper_main_pids() == pids, "the helper's pid changed during the item "
                                                  "(a new session?); nothing killed")
                adb("shell", "kill", "-9", str(pids[0]))
                killed = time.monotonic()
                note(f"killed the helper (pid {pids[0]}) mid-sound")
                wait_mixes(before, KILL_MIX_WAIT, "the rules gone with the helper")
                stop_tone(TEST_APP)
                no_children("no pw-cat child after the helper's kill",
                            max(0.2, CHILD_WAIT - (time.monotonic() - killed)))
                changed = keys_changed(keys, audio_keys())
                check(not changed, f"the phone's audio settings changed: {changed}")
                note("rules gone, no child left, the settings table as before")
                wait_ready(READY_WAIT)
                ok = True
            finally:
                with cleanup_block():
                    cleanup(ok, ("stop the test app", lambda: stop_tone(TEST_APP)),
                            ("close the test window", lambda: w and close_test_window(w, win)))

    def audio_rule_limit_is_reported(self):
        """Item 60: with the helper's cap file at 1 (written before the rig's lanternd restart,
        so the new helper reads it), the test app's window gets both rules (`on`/`on`), the second
        test app's window still opens and its status says both halves `unavailable`, "the
        phone's limit of audio rules is reached"; the phone lists two more audio mixes, not
        four."""
        with AudioRig(60, cap=1, apps=(TEST_APP, TEST_APP_B)):
            opened = []
            ok = False
            try:
                audio_guard(60)
                before = mixes_now(60)
                w, a = open_test_window(TEST_APP, "audio-60-a")
                opened.append((w, a))
                wait_audio(a, "on", "on", AUDIO_ON_WAIT)
                w, b = open_test_window(TEST_APP_B, "audio-60-b")
                opened.append((w, b))
                wait_audio(b, "unavailable", "unavailable", AUDIO_ON_WAIT, msg=LIMIT_MSG)
                wait_mixes(before + 2, MIX_WAIT, "the first window's two rules only")
                note("the second window opened; both halves unavailable at the phone's limit")
                ok = True
            finally:
                with cleanup_block():
                    cleanup(ok, *[(f"close window {x}", lambda w=w, x=x: close_test_window(w, x))
                                  for w, x in reversed(opened)])

    # --- Plan 8a: AI agents through `lantern mcp` ----------------------------------------------

    def agent_reads_settings_tree(self):
        """Item 44 (automatic, SERIAL): an agent opens Settings and reads its tree (at least 50
        elements, some with text, not truncated). Within 1 s after the read
        accessibility_enabled reads 1 (Lantern's UiAutomation connection is attached; it is held
        2 s after the last read), 3 s after it the value read before the item (the item never
        writes it), and then `uiautomator dump` works (the connection was released); its file
        is deleted unread. The helper logged `ui: attached` and `ui: detached` and no element
        text (compared in memory, never printed)."""
        mcp = None
        wins = []
        dumped = []  # the dump file is owed once its command may have run
        ok = False
        try:
            wait_ready(15)
            check(not settings_windows(status()), "Settings already has a Lantern window (the "
                                                  "agent would act in it): close it and run again")
            wait_ui_released()
            before = a11y_enabled()
            a11y_original()
            note(f"accessibility_enabled before the item: {before}")
            if before == "1":
                raise CannotJudge("accessibility_enabled is 1 before the item (an accessibility "
                                  "service is on): Lantern's attach and release can't be seen")
            since = phone_now()
            kept = settings_before()  # F2
            mcp = McpClient("agent-44")
            mcp.start()
            win, reused = agent_open(mcp, SETTINGS, wins, "44")
            got, tree = read_tree(mcp, win)
            done = time.monotonic()
            check(got, f"read_tree: {tool_refusal(tree)}")
            during = a11y_enabled()
            took = time.monotonic() - done
            check(took <= A11Y_DURING, f"the setting was read {took:.1f} s after the tree "
                                       f"(more than {A11Y_DURING} s: can't judge); run again")
            check(during == "1", f"accessibility_enabled read {during!r} right after the read, "
                                 "want 1 (Lantern's connection attached)")
            elements = tree.get("elements", [])
            texts = tree_texts(tree)
            note(f"tree: {len(elements)} elements, {len(texts)} distinct texts, "
                 f"truncated={tree.get('truncated')}")
            check(len(elements) >= 50, f"{len(elements)} elements (want at least 50)")
            check(texts, "no element has text")
            check(tree.get("truncated") is False, "the tree was truncated")
            time.sleep(max(0.0, done + A11Y_SETTLE - time.monotonic()))
            after = a11y_enabled()
            check(after == before, f"accessibility_enabled reads {after!r} {A11Y_SETTLE:.0f} s "
                                   f"after the read, want {before!r} (as before the item)")
            owe_dump()
            dumped.append(SERIAL)
            out = adb("shell", "uiautomator", "dump", UI_DUMP_44, timeout=30)
            check("dumped to" in out, "uiautomator dump exited 0 without saying it dumped "
                                      "(its output is not printed)")
            note("uiautomator dump worked: the connection was released")
            helper = [m for _, m in logcat_since(since, ["lantern"])]
            check("ui: attached" in helper, "the helper logged no `ui: attached`")
            check("ui: detached" in helper, "the helper logged no `ui: detached`")
            words = [t for t in texts if len(t) >= 4]
            leaked = [m for _, m in logcat_since(since, ["lantern", "LanternCompanion"])
                      if any(t in m for t in words)]
            check(not leaked, f"{len(leaked)} helper/companion log line(s) hold element text "
                              "(not printed)")
            check_settings_kept(kept)
            ok = True
        finally:
            with cleanup_block():
                cleanup(ok, ("delete the dump file", lambda: dumped and delete_dump()),
                        *agent_window_steps(lambda: mcp, wins))

    def agent_taps_and_goes_back(self):
        """Item 45 (automatic, SERIAL): an agent reads Settings' tree, taps the entry whose text
        is Battery (else Storage). It taps only an entry the tree does not mark offscreen: while
        neither is unmarked (offscreen, or not laid out at all), it scrolls the content up (at
        most SCROLLS_45 times, reading the tree after each; none shows: fails, tapping nothing,
        saying whether they were offscreen or not in the tree at all). It
        then waits for a tree whose texts differ, presses back and waits for the top page's
        texts again, then takes a screenshot (a PNG of the window's video size; header read
        only). Display 0's focused app is read before the first scroll and is the same after
        the scrolls and at the end (compared, never printed)."""
        mcp = None
        wins = []
        ok = False
        try:
            wait_ready(15)
            check(not settings_windows(status()), "Settings already has a Lantern window (the "
                                                  "agent would act in it): close it and run again")
            kept = settings_before()  # F2
            mcp = McpClient("agent-45")
            mcp.start()
            win, reused = agent_open(mcp, SETTINGS, wins, "45")
            got, top = read_tree(mcp, win)
            check(got, f"read_tree: {tool_refusal(top)}")
            # Read before the first scroll: the scrolls are inside the display-0 check.
            focus = display0_focus()
            check(focus, "display 0's focused app could not be read")
            # Acceptance 26 Nov: the tree also lists rows below a short window (marked
            # offscreen; a tap on one is refused `outside`), and a list may lay out no rows
            # below it at all: scroll until a target shows.
            target = element_with_text(top, TARGETS, visible=True)
            listed = bool(element_with_text(top, TARGETS))
            scrolls = 0
            while not target and scrolls < SCROLLS_45:
                tool_ok(mcp, "scroll", window=win, x=top["width"] // 2, y=top["height"] // 2,
                        dy=-SCROLL_NOTCHES_45)
                scrolls += 1
                got, top = read_tree(mcp, win)
                check(got, f"read_tree after a scroll: {tool_refusal(top)}")
                target = element_with_text(top, TARGETS, visible=True)
                listed = listed or bool(element_with_text(top, TARGETS))
            check(target or listed, f"neither {' nor '.join(TARGETS)} is in Settings' tree at "
                                    f"all after {scrolls} scrolls (not even offscreen: the list "
                                    "lays out no rows below the window, or the entries are "
                                    "named differently); nothing was tapped")
            check(target, f"{' and '.join(TARGETS)} are still offscreen after {scrolls} scrolls; "
                          "nothing was tapped")
            if scrolls:
                note(f"scrolled {scrolls} time(s) to bring the target entry into view")
                check(display0_focus() == focus,
                      "display 0's focused app changed during the scrolls (not printed)")
            top_texts = tree_texts(top)
            tool_ok(mcp, "tap", window=win, element=target)
            note("tapped the target entry")

            def page(test):
                got, t = read_tree(mcp, win)
                return got and test(tree_texts(t), top_texts)
            _, secs = wait_until("a sub-page's tree", 10, lambda: page(page_changed),
                                 interval=0.5)
            note(f"another page {secs:.1f} s after the tap")
            tool_ok(mcp, "press_key", window=win, key="back")
            _, secs = wait_until("the top page again", 10, lambda: page(top_page_again),
                                 interval=0.5)
            note(f"the top page again {secs:.1f} s after back")
            listed = [w for w in tool_ok(mcp, "list_windows", serial=SERIAL)["windows"]
                      if w["win"] == win]
            check(listed, f"window {win} is not listed")
            want = video_size(listed[0]["w"], listed[0]["h"])
            shot = tool_ok(mcp, "screenshot", window=win)
            scale = shot.get("scale") or 1
            size = png_size(shot.get("png", ""))
            note(f"screenshot {shot.get('width')}x{shot.get('height')} scale {scale}, PNG {size}")
            check((shot.get("width"), shot.get("height")) == want,
                  f"screenshot size {shot.get('width')}x{shot.get('height')}, want {want}")
            check(size == (-(-want[0] // scale), -(-want[1] // scale)),
                  f"PNG {size}, want {want} / {scale}")
            check(display0_focus() == focus, "display 0's focused app changed (not printed)")
            check_settings_kept(kept)
            ok = True
        finally:
            with cleanup_block():
                cleanup(ok, *agent_window_steps(lambda: mcp, wins))

    def agent_types_into_test_screen(self):
        """Item 46 (automatic, SERIAL): with the companion ready on the current link and its
        test screen enabled, an agent opens it, taps its editable field (from the tree) and types
        TEXT_46; the test screen logs it within 10 s; it came through UI automation (design
        amendment 21): the helper logged `ui: type win=<its window> done` and the Lantern keyboard
        committed nothing; no line of the helper's or the companion's log holds it. Cleanup
        disables the test screen."""
        mcp = None
        wins = []
        ok = False
        try:
            wait_ready(15)
            companion_ready_with_test_screen()
            since = phone_now()
            kept = settings_before()  # F2
            mcp = McpClient("agent-46")
            mcp.start()
            win, reused = agent_open(mcp, COMPANION, wins, "46")
            check(test_activity_listed(), "the test screen was disabled again after it was "
                                          "enabled (a new companion link resets it); run again")

            def field():
                got, tree = read_tree(mcp, win)
                return got and editable_element(tree)
            target, _ = wait_until("the test screen's editable field", 10, field, interval=0.5)
            tool_ok(mcp, "tap", window=win, element=target)
            tool_ok(mcp, "type_text", window=win, text=TEXT_46)
            want = f"text={TEXT_46}"
            _, secs = wait_until("the test screen logs the typed text", 10,
                                 lambda: want in [m for _, m in logcat_since(since, ["LanternTest"])],
                                 interval=0.5)
            note(f"LanternTest: {want} after {secs:.1f} s")
            through_ui_automation(since, win)
            leaked = [m for _, m in logcat_since(since, ["lantern", "LanternCompanion"])
                      if TEXT_46 in m or "agent 46" in m]
            check(not leaked, f"{len(leaked)} helper/companion log line(s) hold the typed text")
            check_settings_kept(kept)
            ok = True
        finally:
            with cleanup_block():
                cleanup(ok, *agent_window_steps(lambda: mcp, wins),
                        ("disable the test screen", lambda: test_activity(False)))

    def his_input_pauses_the_agent(self):
        """Item 47 (automatic, SERIAL; refuses a locked desktop without --nested, where debug
        steps never start): "his" Settings window (`lantern open --phone SERIAL`) scrolls four
        times, 2 s apart; meanwhile an agent's tap on the companion's test screen (opened through
        open_app) is refused user_active and its read_tree works; 4 s after his last step the
        tap goes through."""
        check(NESTED or not desktop_locked(),
              "item 47 needs an unlocked desktop (his window's debug steps never start on a "
              "locked one): unlock it or run with --nested")
        mcp = None
        his = None
        wins = []
        ok = False
        try:
            wait_ready(15)
            check(not settings_windows(status()), "Settings already has a Lantern window (his "
                                                  "steps would go to it): close it and run again")
            companion_ready_with_test_screen()
            kept = settings_before()  # F2
            mcp = McpClient("agent-47")
            mcp.start()
            win, reused = agent_open(mcp, COMPANION, wins, "47")
            check(test_activity_listed(), "the test screen was disabled again after it was "
                                          "enabled (a new companion link resets it); run again")
            listed = [w for w in tool_ok(mcp, "list_windows", serial=SERIAL)["windows"]
                      if w["win"] == win]
            check(listed, f"window {win} is not listed")
            x, y = listed[0]["w"] // 2, listed[0]["h"] // 2
            his = Window(SETTINGS, "agent-47-his", phone=SERIAL,
                         debug_input=("focus;" if NESTED else "") + HIS_STEPS)
            wait_until("his window opened", 15,
                       lambda: abort_if(his.p.poll() is not None, "his window exited")
                       or his.find("opened"))

            def his_steps(n):
                abort_if(his.p.poll() is not None, "his window exited")
                return len(sent := [t for t in debug_steps_sent(his)]) >= n and sent
            wait_until("his first step", 15, lambda: his_steps(1 + bool(NESTED)), interval=0.05)
            time.sleep(HIS_SETTLE)  # his first step's frame reaches lanternd (logged just before)
            got, body = mcp.call("tap", window=win, x=x, y=y)
            check(not got and body.get("error") == "user_active",
                  "an agent tap while he scrolls was not refused user_active: "
                  + ("it went through" if got else tool_refusal(body)))
            note(f"tap refused: user_active (retry_ms {body.get('retry_ms')})")
            got, tree = read_tree(mcp, win)
            check(got, f"read_tree during his input: {tool_refusal(tree)}")
            note("read_tree during his input works")
            sent, _ = wait_until("his last step", 20, lambda: his_steps(4 + bool(NESTED)),
                                 interval=0.1)
            time.sleep(max(0.0, sent[-1] + HIS_QUIET - time.time()))
            got, body = mcp.call("tap", window=win, x=x, y=y)
            check(got, f"the tap {HIS_QUIET:.0f} s after his last step: {tool_refusal(body)}")
            note(f"the tap goes through {HIS_QUIET:.0f} s after his last step")
            check_settings_kept(kept)
            ok = True
        finally:
            with cleanup_block():
                cleanup(ok, ("close his window", lambda: his and his.kill()),
                        ("note his last step", lambda: his and note_synthetic_steps(his)),
                        *agent_window_steps(lambda: mcp, wins),
                        ("disable the test screen", lambda: test_activity(False)))

    def agent_open_takes_no_focus(self):
        """Item 48 (automatic, SERIAL, real desktop unlocked; refuses --nested and a locked
        desktop, and a Settings window already open, whose reuse would prove nothing): KWin's
        active window is the same before and after an agent opens Settings (once KWin lists its
        window); then close_window closes it. Its first agent call waits until HIS_QUIET s after
        an earlier item's last synthetic step (item 47's), if any."""
        check(not NESTED, "item 48 needs the real desktop (KWin's active window): run it "
                          "without --nested")
        check(not desktop_locked(), "item 48 needs the real desktop unlocked: unlock it")
        mcp = None
        wins = []
        ok = False
        try:
            wait_ready(15)
            check(not settings_windows(status()), "Settings already has a Lantern window (a "
                                                  "reuse proves nothing): close it and run again")
            before = active_class()
            kept = settings_before()  # F2
            wait_after_synthetic_steps()  # item 47's input pauses agents on the phone
            mcp = McpClient("agent-48")
            mcp.start()
            win, reused = agent_open(mcp, SETTINGS, wins, "48")
            check(not reused, "open_app reused a window")
            wait_until("KWin lists the window", 10,
                       lambda: (d := kwin_on(SETTINGS, FIND, "lantern_count")) and "count=1" in d[0],
                       interval=0.3)
            check(active_class() == before, "the agent's window took the keyboard focus "
                                            "(KWin's active window changed; not printed)")
            note("KWin's active window unchanged")
            close_agent_window(mcp, win)
            note(f"close_window closed window {win}")
            check_settings_kept(kept)
            ok = True
        finally:
            with cleanup_block():
                cleanup(ok, *agent_window_steps(lambda: mcp, wins))

    def ui_automation_in_use_by_another_tool(self):
        """Item 49 (automatic, SERIAL): once Lantern's UiAutomation connection is released
        (accessibility_enabled back to its original, 3 s since the last agent read), another
        tool holds UiAutomation (`uiautomator events`, found with `pidof uiautomator`); an
        agent's read_tree is refused ui_in_use and the holder keeps running; killed by its pid,
        read_tree works again within 5 s. Cleanup kills any uiautomator it started. Its first
        agent call waits until HIS_QUIET s after an earlier item's last synthetic step (item
        47's), if any: his input pauses agents on the phone for 3 s."""
        mcp = None
        wins = []
        ok = False
        try:
            wait_ready(15)
            check(not settings_windows(status()), "Settings already has a Lantern window (the "
                                                  "agent would act in it): close it and run again")
            original = a11y_original()
            if original == "1":
                raise CannotJudge("accessibility_enabled was 1 before the agent items (an "
                                  "accessibility service is on): the release can't be seen")
            wait_after_synthetic_steps()  # item 47's input pauses agents on the phone
            mcp = McpClient("agent-49")
            mcp.start()
            win, reused = agent_open(mcp, SETTINGS, wins, "49")

            def released():
                quiet = LAST_TREE_READ is None or time.monotonic() - LAST_TREE_READ >= UI_RELEASED_AFTER
                return quiet and a11y_enabled() == original
            _, secs = wait_until("Lantern's UiAutomation connection released", 15, released,
                                 interval=0.5)
            note(f"released ({secs:.1f} s)")
            kept = settings_before()  # F2: after the release, before the holder or a read
            check(not uiautomator_pids(), "a uiautomator is already running on the phone "
                                          "(another tool): stop it and run again")
            holder, hpid = start_holder()

            def holding():
                abort_if(holder.poll() is not None, "the uiautomator holder exited at start "
                                                    "(was a UiAutomation connection still attached?)")
                return hpid in uiautomator_pids()
            wait_until("the uiautomator holder running", 15, holding, interval=0.3)
            note(f"holder running (pid {hpid}, printed by its own shell)")
            got, body = read_tree(mcp, win)
            check(not got and body.get("error") == "ui_in_use"
                  and "in use by another tool" in body.get("message", ""),
                  "read_tree with another tool holding UiAutomation: "
                  + ("it worked" if got else tool_refusal(body)))
            note(f"read_tree refused: {tool_refusal(body)}")
            check(holder.poll() is None and hpid in uiautomator_pids(),
                  "the other tool's uiautomator stopped (Lantern must never take it over)")
            kill_phone_pid(hpid)
            wait_until("the holder gone", 5, lambda: hpid not in uiautomator_pids(), interval=0.3)
            _, secs = wait_until("read_tree works again", 5, lambda: read_tree(mcp, win)[0],
                                 interval=0.5)
            note(f"read_tree works again {secs:.1f} s after the kill")
            check_settings_kept(kept)
            ok = True
        finally:
            with cleanup_block():
                cleanup(ok, ("stop the uiautomator holder it started", stop_holders),
                        *agent_window_steps(lambda: mcp, wins))

    def agent_types_while_his_window_is_focused(self):
        """Item 50 (automatic, SERIAL, real desktop unlocked; refuses --nested, a locked desktop
        and a Settings window already open): "his" Settings window (`lantern open --phone
        SERIAL`, as he opens it) is made KWin's active window (ACTIVATE; with --manual by his
        click, `his_click_activates`); the phone's focused display
        (`mTopFocusedDisplayId`) reads his window's display. An agent opens the companion's test
        screen: KWin's active window stays his, and (a) within HOLD_WAIT s of KWin listing the
        agent's window the phone's focused display is his again and stays so for HOLD_FOR s
        (design amendments 19, 20). Then, whether (a) held or not (both are reported), (b) the
        agent taps the test screen's field (the phone's focused display is his again within 3 s:
        the tap's restore) and types TEXT_50 (design amendment 21: through UI automation; the set
        may move the phone's focus to the agent's display for the moment of the type, and lanternd
        hands it back): the focused display is his window's again within 3 s after the type, the
        test screen logs the text within 10 s, the helper logged `ui: type win=<the agent's
        window> done` and the Lantern keyboard committed nothing since before the type; KWin's
        active window is still his; no helper or companion line holds the text. The phone's clock
        (ms) is read before his window opens: the log is read from there, and the focused display
        is read and timed after his window is active, after the agent's open ((a)'s wait done,
        so the mark doesn't widen (a)'s limit), after the tap, immediately before the type, right
        after it (a diagnostic) and after the type's restore. On a (b) failure the timeline is printed
        with the helper's `ui: type` lines (whole-line matches only: a window id, an outcome and a
        time, never text; the last 40). Cleanup closes his window and the agent's and disables
        the test screen."""
        check(not NESTED, "item 50 needs the real desktop (KWin's active window): run it "
                          "without --nested")
        check(not desktop_locked(), "item 50 needs the real desktop unlocked: unlock it")
        mcp = None
        his = None
        wins = []
        ok = False
        failures = []
        marks = []

        def mark(label):
            at = phone_now_ms()
            display = top_focused_display()
            text = f"{label}: focused display {display}"
            marks.append((at, text))
            note(f"timeline: +{round((at - since) * 1000)} ms {text}")
            return at, display
        try:
            wait_ready(15)
            check(not settings_windows(status()), "Settings already has a Lantern window (his "
                                                  "window must be a new one): close it and run "
                                                  "again")
            companion_ready_with_test_screen()
            kept = settings_before()  # F2
            since = phone_now_ms()  # before his window: the log is read from here
            his = Window(SETTINGS, "agent-50-his", phone=SERIAL)
            opened, _ = wait_until("his window opened", 15,
                                   lambda: abort_if(his.p.poll() is not None, "his window exited")
                                   or his.find("opened"))
            his_display = int(opened[-1][1].get("phone_display", -1))
            check(his_display >= 0, "his window's log names no phone_display")
            his_class = app_id_of(SETTINGS)
            wait_until("KWin lists his window", 10,
                       lambda: (d := kwin_on(SETTINGS, FIND, "lantern_count")) and "count=1" in d[0],
                       interval=0.3)
            if MANUAL_RUN:
                his_click_activates(his_class)
            else:
                kwin_on(SETTINGS, ACTIVATE, "lantern_activate")
            wait_until("his window KWin's active one", 5, lambda: active_class() == his_class,
                       interval=0.3)
            wait_until(f"the phone's focused display on his window's ({his_display})", 5,
                       lambda: top_focused_display() == his_display, interval=0.3)
            note(f"his window: display {his_display}, KWin's active window, the phone's focus")
            mark("his window KWin's active")
            wait_after_synthetic_steps()  # item 47's input pauses agents on the phone
            mcp = McpClient("agent-50")
            mcp.start()
            win, reused = agent_open(mcp, COMPANION, wins, "50")
            check(not reused, "open_app reused a window (a companion window was already open)")
            check(test_activity_listed(), "the test screen was disabled again after it was "
                                          "enabled (a new companion link resets it); run again")
            wait_until("KWin lists the agent's window", 10,
                       lambda: (d := kwin_on(COMPANION, FIND, "lantern_count"))
                       and "count=1" in d[0], interval=0.3)
            check(active_class() == his_class, "the agent's window took the keyboard focus "
                                               "(KWin's active window is not his)")
            try:
                _, secs = wait_until(f"(a) the phone's focused display back on his window's "
                                     f"({his_display}) after the agent's open", HOLD_WAIT,
                                     lambda: top_focused_display() == his_display,
                                     interval=HOLD_EVERY)
                end = time.monotonic() + HOLD_FOR
                while time.monotonic() < end:
                    time.sleep(HOLD_EVERY)
                    now = top_focused_display()
                    check(now == his_display, f"(a) the phone's focused display moved to {now} "
                                              f"after the agent's open (his window's is "
                                              f"{his_display})")
                note(f"(a) the phone's focus is his window's {secs:.1f} s after the agent's "
                     f"window mapped and held {HOLD_FOR:g} s; KWin's active window is his")
            except Fail as e:
                failures.append(str(e))
                note(f"(a) FAILED: {e}; going on with (b)")
            # After (a)'s wait, so the mark's own reads don't widen (a)'s limit (fix 6 round 1).
            mark("after the agent's open")

            def field():
                got, tree = read_tree(mcp, win)
                return got and editable_element(tree)
            target, _ = wait_until("the test screen's editable field", 10, field, interval=0.5)
            tool_ok(mcp, "tap", window=win, element=target)
            mark("after the tap")
            try:
                wait_until(f"the phone's focused display back on his window's ({his_display}) "
                           f"after the tap", 3, lambda: top_focused_display() == his_display,
                           interval=0.3)
            except Fail as e:
                failures.append(str(e))
            type_at, before = mark("before the type")
            tool_ok(mcp, "type_text", window=win, text=TEXT_50)
            # The set may move the phone's focus to the agent's display for a moment (Android's
            # accessibility action); lanternd hands it back after the type's result (amendment
            # 21, fix 6 round 1). The immediate read is a diagnostic; the check is the hand-back.
            _, after = mark("right after the type")
            if after != before:
                note(f"(b) the type moved the phone's focused display from {before} to {after}; "
                     f"waiting for lanternd's restore")
            try:
                wait_until(f"(b) the phone's focused display back on his window's ({his_display}) "
                           f"after the type", 3, lambda: top_focused_display() == his_display,
                           interval=0.3)
            except Fail as e:
                failures.append(str(e))
            mark("after the type's restore")
            want = f"text={TEXT_50}"
            try:
                _, secs = wait_until("the test screen logs the typed text", 10,
                                     lambda: want in [m for _, m in
                                                      logcat_since(since, ["LanternTest"])],
                                     interval=0.5)
                note(f"(b) LanternTest: {want} after {secs:.1f} s")
                try:
                    through_ui_automation(type_at, win)
                except Fail as e:
                    failures.append(f"(b) {e}")
            except Fail:
                lines = logcat_since(since, ["lantern"])
                if not ui_type_outcomes(lines, win):
                    note(f"helper: no `ui: type win={win}` line since the read before his window")
                for line in timeline_lines(marks, lines, since):
                    note(line)
                failures.append("(b) the agent's text never reached its window's test screen "
                                f"while his window was focused (his window's display is "
                                f"{his_display}; the timeline and the helper's type lines are "
                                f"above)")
            check(active_class() == his_class, "KWin's active window is not his after the "
                                               "agent typed")
            leaked = [m for _, m in logcat_since(since, ["lantern", "LanternCompanion"])
                      if TEXT_50 in m or "agent 50" in m]
            if leaked:
                failures.append(f"{len(leaked)} helper/companion log line(s) hold the typed text")
            try:
                check_settings_kept(kept)
            except Fail as e:
                failures.append(str(e))
            check(not failures, "; ".join(failures))
            ok = True
        finally:
            with cleanup_block():
                cleanup(ok, ("close his window", lambda: his and his.kill()),
                        *agent_window_steps(lambda: mcp, wins),
                        ("disable the test screen", lambda: test_activity(False)))

    # --- Plan 8b: an agent's clipboard, notifications and unlock through `lantern mcp` -----

    def agent_clipboard(self):
        """Item 51 (automatic, SERIAL; refuses a phone that reads locked or whose lock state is
        unreadable, before any change): an agent reads the phone's clipboard (kept in memory for
        the restore, never printed; a clip marked sensitive or without plain text ends the item
        unjudged before anything is written), writes `lantern-agent-<tag>` (Klipper still holds
        his text CLIP_PC_QUIET s later, and again after the paste), reads it back (not
        sensitive), opens the companion's test screen with open_app, taps its field and presses
        key 279 (paste): the test screen logs the text within 10 s. The helper logged the
        agent's write once, no phone copy to the PC and no line with the tag; no agent lock read
        broke the stretch order (ruling C2). With `clipboard_sync = false` (settings.toml saved
        and restored as item 17 does) a second write and read work and Klipper is unchanged.
        Cleanup, each step guarded: Klipper's text (only if it changed to a text holding the
        item's tag; a copy he made during the item is left alone), settings.toml, the
        phone's earlier text written back (else it says the phone holds the test text), the
        window, the test screen."""
        locked = device_locked()
        check(locked is not True, "item 51: the phone is locked: unlock it first")
        check(locked is False, "item 51: the phone's lock state is unreadable (dumpsys trust)")
        path = settings_file()
        saved_file = path.read_bytes() if path.exists() else None
        mcp = None
        wins = []
        pc = None  # Klipper's text, saved inside the try
        prior = None  # the phone's clipboard as read_clipboard answered: memory only
        wrote = []  # the phone's clipboard may hold the test text
        tag = f"{os.getpid()}{int(time.time()) % 100000}"
        text1, text2 = f"{CLIP_TAG}{tag}", f"{CLIP_TAG}{tag}-off"
        ok = False
        try:
            wait_ready(15)
            check(not companion_windows(status()), "a companion window is already open (the "
                                                   "agent would act in it): close it and run "
                                                   "again")
            pc = pc_clipboard()
            note(f"saved the PC clipboard text ({len(pc)} chars)")
            note(f"{path}: " + (f"saved ({len(saved_file)} bytes)" if saved_file is not None
                                else "absent"))
            kept = settings_before()  # F2: the test screen's tree is read below
            wait_after_synthetic_steps()  # an earlier item's input pauses agents on the phone
            mcp = McpClient("agent-51")
            mcp.start()
            prior = tool_ok(mcp, "read_clipboard", timeout=UNLOCK_CALL_WAIT, serial=SERIAL)
            if not restorable(prior):
                raise CannotJudge("the phone's clipboard holds a clip marked sensitive or no "
                                  "plain text, which the item could not put back; nothing was "
                                  "written (copy some ordinary text on the phone, run again)")
            note("read the phone's clipboard (kept in memory for the restore, not printed)")
            since = phone_now()
            # 1. The agent's write: the phone only, never the PC.
            wrote.append(True)
            body = tool_ok(mcp, "write_clipboard", timeout=UNLOCK_CALL_WAIT, serial=SERIAL,
                           text=text1)
            check(body.get("written") is True, "write_clipboard did not answer written: true")
            time.sleep(CLIP_PC_QUIET)
            check(pc_clipboard() == pc, f"Klipper's text changed within {CLIP_PC_QUIET:g} s of "
                                        "the agent's write (it must reach the phone only)")
            note(f"write_clipboard: written; Klipper unchanged {CLIP_PC_QUIET:g} s later")
            # 2. Read back.
            body = tool_ok(mcp, "read_clipboard", timeout=UNLOCK_CALL_WAIT, serial=SERIAL)
            check(body.get("text") == text1 and body.get("sensitive") is False,
                  "read_clipboard did not answer the written text with sensitive false")
            note("read_clipboard: the written text, sensitive false")
            # 3. Pasted on the phone: the test screen (enabled on the current link).
            companion_ready_with_test_screen()
            win, reused = agent_open(mcp, COMPANION, wins, "51")
            check(test_activity_listed(), "the test screen was disabled again after it was "
                                          "enabled (a new companion link resets it); run again")

            def field():
                got, tree = read_tree(mcp, win)
                return got and editable_element(tree)
            target, _ = wait_until("the test screen's editable field", FIELD_WAIT, field,
                                   interval=0.5)
            tool_ok(mcp, "tap", window=win, element=target)
            tool_ok(mcp, "press_key", window=win, key=PASTE_KEY)
            want = f"text={text1}"
            _, secs = wait_until("the test screen logs the pasted text", PASTE_WAIT,
                                 lambda: want in [m for _, m in
                                                  logcat_since(since, ["LanternTest"])],
                                 interval=0.5)
            note(f"LanternTest: {want} after {secs:.1f} s")
            check(pc_clipboard() == pc, "Klipper's text changed by the end of the paste (the "
                                        "agent's write must reach the phone only)")
            # 4. The helper: the write once, no echo to the PC, no text.
            helper = [m for _, m in logcat_since(since, ["lantern"])]
            line = f"clip: agent write ({len(text1)} chars) set on the phone"
            check(helper.count(line) == 1, f"the helper logged `{line}` {helper.count(line)} "
                                           "times, want once")
            echoes = [m for m in helper if m.startswith("clip: phone copy (")]
            check(not echoes, f"the agent's write went to the PC: the helper logged {echoes}")
            leaked = [m for m in helper if tag in m]
            check(not leaked, f"{len(leaked)} helper log line(s) hold the written text")
            problems = agent_stretch_problems([m for m in helper if m.startswith("lock: ")])
            check(not problems, "; ".join(problems))
            note(f"helper: `{line}` once, no phone copy to the PC, no line with the text")
            # 5. With clipboard sync off: still the phone's clipboard only.
            edit_settings(saved_file, "clipboard_sync", "false")
            time.sleep(SETTINGS_APPLY)
            body = tool_ok(mcp, "write_clipboard", timeout=UNLOCK_CALL_WAIT, serial=SERIAL,
                           text=text2)
            check(body.get("written") is True, "with clipboard_sync = false: write_clipboard "
                                               "did not answer written: true")
            body = tool_ok(mcp, "read_clipboard", timeout=UNLOCK_CALL_WAIT, serial=SERIAL)
            check(body.get("text") == text2, "with clipboard_sync = false: read_clipboard did "
                                             "not answer the second written text")
            time.sleep(CLIP_PC_QUIET)
            check(pc_clipboard() == pc, "Klipper's text changed with clipboard_sync = false")
            note("clipboard_sync = false: write and read work, Klipper unchanged")
            check_settings_kept(kept)
            ok = True
        finally:
            with cleanup_block():
                # His PC clipboard first, then his settings, then the phone's own clipboard.
                def restore_pc():
                    # Only when it changed: a set makes a new PC selection, which lanternd
                    # (clipboard sync on) sends to every live phone, racing the write-back below.
                    # And only when the text there is the item's own (its tag, a leak): a text
                    # without it is a copy he made during the item, never overwritten (S-N2).
                    if pc is None:
                        return
                    now = pc_clipboard()
                    if now == pc:
                        return
                    if f"{CLIP_TAG}{tag}" in now:
                        klipper("setClipboardContents", pc)
                        note("restored the PC clipboard text")
                    else:
                        note("Klipper holds a newer copy without the item's tag (his own): not "
                             "restored")

                def restore_file():
                    if saved_file is None:
                        path.unlink(missing_ok=True)
                    else:
                        path.write_bytes(saved_file)
                    note(f"settings.toml as before ({'absent' if saved_file is None else 'restored'})")

                def restore_phone():
                    if not wrote:
                        return
                    if prior is not None and restorable(prior):
                        tool_ok(mcp, "write_clipboard", timeout=UNLOCK_CALL_WAIT, serial=SERIAL,
                                text=prior["text"])
                        note("wrote the phone's earlier clipboard text back")
                    else:
                        note("the phone's clipboard holds the test text")
                cleanup(ok, ("restore the PC clipboard", restore_pc),
                        ("restore settings.toml", restore_file),
                        ("put the phone's clipboard back", restore_phone),
                        *agent_window_steps(lambda: mcp, wins),
                        ("disable the test screen", lambda: test_activity(False)))

    def agent_notifications(self):
        """Item 52 (automatic, SERIAL, real session bus and desktop unlocked; refuses --nested
        and a locked desktop, where KWin's active window means nothing; Lantern's own popups of
        the test notifications show on his desktop, and the item does not depend on them): with
        the companion's test screen enabled and no companion window open, a synthetic
        notification (`Lantern test 52 <marker>`) is listed by list_notifications within 10 s
        (one entry with that title, compared in memory, and the companion's package);
        open_notification of its key opens a new window (owed like open_app's spawn), the
        intent fires on that Lantern display (not 0), KWin's active window is unchanged, and
        within 5 s the key is no longer listed. A second one, with that window still open, is
        opened in the same window (reused) and fires on the same display. Only the suite's own
        synthetic notifications are ever opened. Cleanup: the window, the test notifications
        cancelled, then the test screen."""
        real_bus_only(52)
        check(not desktop_locked(), "item 52 needs the real desktop unlocked (KWin's active "
                                    "window): unlock it")
        mcp = None
        wins = []
        posted = []  # the test notification ids it posted (each cancelled in its cleanup)
        ok = False
        try:
            wait_ready(15)
            check(not companion_windows(status()), "a companion window is already open "
                                                   "(open_notification would reuse it): close "
                                                   "it and run again")
            self._notif_setup()
            wait_after_synthetic_steps()  # open_notification is an action: his input pauses it
            mcp = McpClient("agent-52")
            mcp.start()
            since = phone_now()
            first_id, second_id = TEST_IDS_52

            def listed(nid):
                marker = new_marker()
                title, text = synthetic(marker, 52)
                posted.append(nid)
                test_notify("post", nid, title, text, marker)
                entry, secs = wait_until("list_notifications lists the test notification",
                                         LIST_WAIT,
                                         lambda: synthetic_entry(mcp, title), interval=0.5)
                check(entry.get("package") == COMPANION,
                      f"the test notification is listed for {entry.get('package')!r}, want "
                      f"{COMPANION}")
                note(f"listed {secs:.1f} s after the post")
                return marker, entry["key"]

            def fired(marker):
                ds, secs = wait_until(f"notif={marker} in logcat", FIRE_WAIT,
                                      lambda: notif_markers(since, marker), interval=0.5)
                at_once = top_focused_display()
                time.sleep(FOCUS_SETTLE)  # an observation for the run sheet, not judged
                later = top_focused_display()
                note(f"notif={marker} display={ds[0]} {secs:.1f} s after open_notification; the "
                     f"phone's focused display: {at_once} at once, {later} {FOCUS_SETTLE:g} s "
                     "later")
                return ds[0]
            m1, key1 = listed(first_id)
            before = active_class()
            win, reused = agent_open_notification(mcp, key1, wins, "52")
            check(not reused, "open_notification reused a window (no companion window was open)")
            d = fired(m1)
            check(d != "0" and d in display_ids(), f"the intent fired on display {d}, not a "
                                                   "Lantern display")
            check(active_class() == before, "the window open_notification opened took the "
                                            "keyboard focus (KWin's active window changed; not "
                                            "printed)")
            wait_until("the opened notification no longer listed", NOTIF_GONE_WAIT,
                       lambda: all(n.get("key") != key1 for n in tool_ok(
                           mcp, "list_notifications", serial=SERIAL).get("notifications", [])),
                       interval=0.5)
            note("open_notification: a new window on a Lantern display, no focus taken, the key "
                 "no longer listed")
            # A second one while the window is open: the same window, the same display.
            m2, key2 = listed(second_id)
            win2, reused2 = agent_open_notification(mcp, key2, wins, "52")
            check(reused2 and win2 == win, f"the second open_notification answered window "
                                           f"{win2} (reused {reused2}), want window {win} reused")
            d2 = fired(m2)
            check(d2 == d, f"the second notification fired on display {d2}, not {d}")
            check(active_class() == before, "KWin's active window changed after the second "
                                            "open_notification (not printed)")
            note(f"second open_notification: window {win} reused, display {d}")
            ok = True
        finally:
            with cleanup_block():
                # The window, then the cancels (the test screen must still be enabled), then the
                # test screen.
                cleanup(ok, *notif_cleanup_steps(
                    restore=[], windows=agent_window_steps(lambda: mcp, wins), ids=posted,
                    cancel=lambda i: test_notify("cancel", i),
                    screen_off=lambda: test_activity(False)))

    def agent_unlock_when_unlocked(self):
        """Item 53 (automatic, SERIAL; refuses a phone that reads locked or whose lock state is
        unreadable): unlock_phone answers already_unlocked (no detail, no note), twice; after
        each call the helper's log has `lock: agent query: unlocked` and no `lock: phone
        locked`, no agent lock read broke the stretch order (ruling C2), and list_phones does
        not list the phone locked (`lantern status` has no lock field)."""
        locked = device_locked()
        check(locked is not True, "item 53: the phone is locked: unlock it first")
        check(locked is False, "item 53: the phone's lock state is unreadable (dumpsys trust)")
        mcp = None
        ok = False
        try:
            wait_ready(15)
            mcp = McpClient("agent-53")
            mcp.start()
            for n in (1, 2):
                since = phone_now()
                body = tool_ok(mcp, "unlock_phone", timeout=UNLOCK_CALL_WAIT, serial=SERIAL)
                check(body.get("outcome") == "already_unlocked" and "detail" not in body
                      and "note" not in body,
                      f"call {n}: unlock_phone answered {body.get('outcome')!r} (detail "
                      f"{body.get('detail')!r}), want already_unlocked alone")
                lines, _ = wait_until("the helper's `lock: agent query: unlocked`",
                                      HELPER_LOG_WAIT,
                                      lambda: (got := helper_lock_lines(since))
                                      and "lock: agent query: unlocked" in got and got,
                                      interval=0.3)
                stretch = [m for m in lines if m.startswith("lock: phone locked")]
                check(not stretch, f"call {n}: the helper logged {stretch} (a read of an "
                                   "unlocked phone opens no stretch)")
                problems = agent_stretch_problems(lines)
                check(not problems, f"call {n}: " + "; ".join(problems))
                check(phone_listed_locked(mcp) is False,
                      f"call {n}: list_phones lists the phone locked")
                note(f"call {n}: already_unlocked; helper `lock: agent query: unlocked`, no "
                     "stretch; list_phones: not locked")
            ok = True
        finally:
            with cleanup_block():
                cleanup(ok, ("stop lantern mcp", lambda: mcp and mcp.close()))

    def agent_unlock_pin_phone(self):
        """Item 54 (manual, the PIN-locked Motorola only, real session bus and desktop): refused
        before any change with --nested, without --manual, for any other phone, on a locked
        desktop, with Do Not Disturb on, with the phone locked or its lock state unreadable,
        with its saved-PIN row on (the record's `remember_pin`; that path is the run sheet's B4)
        or with clipboard sync off. 1: unlock_phone answers already_unlocked. 2: KEYCODE_SLEEP,
        deviceLocked=1 within 15 s. 3: unlock_phone answers waiting (no saved PIN) with its
        note; one "Unlock your <name>" notice; the helper's log has the stretch opened by the
        agent's read (`lock: phone locked (agent)` before `lock: agent query: locked`, ruling
        C2); list_phones lists the phone locked. 4: two more calls answer waiting; any later
        notice replaces the first id; no `router: unlock requested`. 5: read_clipboard is refused
        `locked` with `phone locked; unlock attempted: waiting`. 5a (Task 3 re-review A-N2):
        Sahaj dismisses the notice; unlock_phone still answers waiting, the notice does not come
        back and the tray's Unlock row is still there (a click on the notice, seen until step 6's
        prompt, ends the item as a click, not a dismissal). 6: Sahaj types the PIN once through the
        tray's Unlock row; the helper's `unlock: ok in` (Lantern's attempt; an unlock by hand
        ends the item at once), then deviceLocked=0. 7: already_unlocked, and read_clipboard
        answers. The item never types a PIN and sends no unlock of its own; it changes nothing on
        the phone but its lock (if it fails before step 6 it says the phone is left locked). His
        PIN entries (STEPS says so up front): one on a pass, one more per mistype, one more to
        unlock the Motorola when the item ends before step 6, one more per re-run."""
        check(not NESTED, "item 54 needs the real session bus and desktop (Lantern's unlock "
                          "notice shows there): run it without --nested")
        check(MANUAL_RUN, "item 54 needs Sahaj to type the PIN once: run it with --manual")
        check(SERIAL == "ZD222LMDFV",
              f"item 54 needs the PIN-locked Motorola: LANTERN_SERIAL=ZD222LMDFV (got {SERIAL})")
        check(not desktop_locked(), "item 54: the Plasma session is locked, so no notification "
                                    "popup shows; unlock it first")
        dnd = do_not_disturb()
        check(dnd is not True, "item 54: Do Not Disturb is on, so no notification popup shows; "
                               "switch it off first")
        if dnd is None:
            note("Do Not Disturb: unreadable, not checked")
        wait_ready(15)
        phone = device_locked()
        check(phone is not True, "item 54: the Motorola is locked: unlock it first")
        check(phone is False, "item 54: the Motorola's lock state is unreadable (dumpsys trust)")
        name = phone_label()
        check(device_record().get("remember_pin") is not True,
              f"item 54: \"Remember {name}'s PIN\" is on (the saved-PIN path is the run sheet's "
              "B4): untick it in Lantern's tray menu first")
        try:
            sync = clipboard_sync_from(settings_file().read_text(errors="replace"))
        except OSError:
            sync = True
        check(sync, "item 54: clipboard_sync is off in settings.toml: switch it on first")
        want = f"Unlock your {name}"
        unlock_label = f"Unlock {name}…"  # the tray's own text: what he sees and is shown
        unlock_row = unlock_label.replace("_", "__")  # as dbusmenu carries it (mnemonic escape)
        mcp = None
        monitor = None
        locked_by_item = []
        ok = False

        def unlock(step):
            body = tool_ok(mcp, "unlock_phone", timeout=UNLOCK_CALL_WAIT, serial=SERIAL)
            note(f"step {step}: unlock_phone -> {body.get('outcome')}"
                 + (f" ({body['detail']})" if body.get("detail") else ""))
            return body

        def no_notice_back(since, when):
            back = notices_titled(monitor, want, since)
            check(not back, f"{when}: unlock_phone brought back the dismissed {want!r} "
                            f"({len(back)} Notify)")
        try:
            monitor = NotifyMonitor("54").__enter__()
            mcp = McpClient("agent-54")
            mcp.start()
            # 1.
            body = unlock(1)
            check(body.get("outcome") == "already_unlocked",
                  f"step 1: unlock_phone answered {body.get('outcome')!r}, want already_unlocked")
            # 2.
            since2 = phone_now()
            locked_by_item.append(True)
            adb("shell", "input", "keyevent", "KEYCODE_SLEEP")
            _, secs = wait_until("deviceLocked=1", LOCK_CHANGE_WAIT,
                                 lambda: device_locked() is True, interval=0.3)
            note(f"step 2: phone locked {secs:.1f} s after KEYCODE_SLEEP")
            # 3.
            calls3 = len(monitor.calls())
            body = unlock(3)
            check(body.get("outcome") == "waiting" and body.get("detail") == "no saved PIN"
                  and body.get("note"),
                  f"step 3: unlock_phone answered {body.get('outcome')!r} (detail "
                  f"{body.get('detail')!r}), want waiting (no saved PIN) with its note")
            shown, secs = wait_until(f"Notify {want!r}", NOTICE_WAIT, lambda: [
                c for c in notices_titled(monitor, want, calls3) if c["id"] is not None],
                interval=0.2)
            check(len(shown) == 1, f"step 3: {len(shown)} Notify {want!r}, want one")
            nid = shown[0]["id"]
            note(f"step 3: Notify {want!r} id={nid} {secs:.1f} s after the call")
            lines = helper_lock_lines(since2)
            opened = [m for m in lines if m.startswith("lock: phone locked (")]
            check(opened[:1] == ["lock: phone locked (agent)"],
                  f"step 3: the lock stretch was opened by {opened[0] if opened else 'nothing'!r}"
                  ", not by the agent's lock read (`lock: phone locked (agent)`); don't copy on "
                  "the PC during the item")
            problems = agent_stretch_problems(lines)
            check(not problems, "step 3: " + "; ".join(problems))
            check(phone_listed_locked(mcp) is True, "step 3: list_phones does not list the phone "
                                                    "locked")
            note("step 3: helper `lock: phone locked (agent)` before `lock: agent query: "
                 "locked`; list_phones: locked")
            # 4.
            for n in (2, 3):
                body = unlock(4)
                check(body.get("outcome") == "waiting",
                      f"step 4: unlock_phone call {n} answered {body.get('outcome')!r}, want "
                      "waiting")
            time.sleep(QUIET)
            stacked = [c for c in notices_titled(monitor, want, calls3)[1:]
                       if c["replaces"] != nid]
            check(not stacked, f"step 4: {len(stacked)} Notify {want!r} did not replace id {nid}")
            sent = [m for _, m in logcat_since(since2, ["lantern"])
                    if m == "router: unlock requested"]
            check(not sent, "step 4: the helper logged `router: unlock requested` with no PIN "
                            "typed")
            note("step 4: waiting twice more; no second notice, no unlock sent")
            # 5.
            got, body = mcp.call("read_clipboard", timeout=UNLOCK_CALL_WAIT, serial=SERIAL)
            if got:
                raise Fail("step 5: read_clipboard on the locked phone answered its clipboard "
                           "(not printed), want the error locked")
            check(body.get("error") == "locked" and str(body.get("message", "")).startswith(
                "phone locked; unlock attempted: waiting"),
                f"step 5: read_clipboard: {tool_refusal(body)}, want locked: phone locked; "
                "unlock attempted: waiting …")
            note(f"step 5: read_clipboard -> {tool_refusal(body)}")
            # 5a. A notice he dismissed stays dismissed; the tray's Unlock row stays.
            ask(f"Dismiss '{want}' now: close its popup with its × (or, if the popup has gone, "
                "remove it from the notification history, bell in the tray). Don't click "
                "Enter PIN… on it.")

            def not_clicked():
                # Also after the dismissal (S-N1): a close seen before the click's own
                # ActionInvoked was the click's, so a late ActionInvoked still ends 5a as one.
                abort_if(notice_clicked(monitor, nid),
                         f"step 5a: Enter PIN… (or the notice itself) was clicked on {want!r}, "
                         "which opens Lantern's PIN dialog: this step needs the notice dismissed "
                         "with its ×. Unlock the phone through that dialog, then run item 54 "
                         "again")

            def dismissed():
                not_clicked()
                abort_if(device_locked() is False, f"{name} was unlocked by hand during step 5a; "
                                                   "unlock it only in step 6, through Lantern")
                return notice_dismissed(monitor, nid)
            _, secs = wait_until(f"{want!r} dismissed", DISMISS_WAIT, dismissed, interval=0.5)
            note(f"step 5a: {want!r} dismissed ({secs:.1f} s)")
            calls5 = len(monitor.calls())
            body = unlock("5a")
            check(body.get("outcome") == "waiting",
                  f"step 5a: unlock_phone answered {body.get('outcome')!r}, want waiting")
            time.sleep(QUIET)
            not_clicked()
            no_notice_back(calls5, "step 5a")
            rows = tray_rows(tray_name())
            check(any(label == unlock_row for label, _ in rows.values()),
                  f"step 5a: the tray's Unlock row ({unlock_label!r}) is gone after the dismissal")
            note(f"step 5a: waiting, no notice brought back, tray row {unlock_label!r} there")
            # 6. His one PIN entry, through Lantern's dialog.
            no_notice_back(calls5, "step 6")  # again, later: a late Notify is caught too
            not_clicked()  # and a late click, before he is asked for the PIN
            since6 = phone_now()
            ask(f"Click '{unlock_label}' in Lantern's tray menu (its notice was dismissed) and "
                f"type the PIN once in Lantern's dialog (waiting up to {MANUAL_WAIT} s). Don't "
                f"unlock {name} by hand.")

            def lantern_unlocked():
                def done():
                    return [m for _, m in logcat_since(since6, ["lantern"])
                            if m.startswith("unlock: ok in ")]
                if done():
                    return done()
                if device_locked() is False:
                    time.sleep(UNLOCK_LOG_GRACE)  # Lantern's own line follows its read
                    abort_if(not done(), f"{name} was unlocked by hand (no `unlock: ok in` from "
                                         "Lantern's attempt): unlock it only through Lantern's "
                                         "dialog")
                return done()
            got, secs = wait_until("the helper's `unlock: ok in` (Lantern's attempt)",
                                   MANUAL_WAIT, lantern_unlocked, interval=0.5)
            note(f"step 6: helper {got[-1]!r} {secs:.1f} s after the step was printed")
            wait_until("deviceLocked=0", LOCK_CHANGE_WAIT, lambda: device_locked() is False,
                       interval=0.3)
            locked_by_item.clear()
            note("step 6: deviceLocked=0")
            # 7.
            body = unlock(7)
            check(body.get("outcome") == "already_unlocked",
                  f"step 7: unlock_phone answered {body.get('outcome')!r}, want already_unlocked")
            got, body = mcp.call("read_clipboard", timeout=UNLOCK_CALL_WAIT, serial=SERIAL)
            if not got:
                raise Fail(f"step 7: read_clipboard after the unlock: {tool_refusal(body)}")
            note("step 7: read_clipboard answers (its text not printed)")
            ok = True
        finally:
            with cleanup_block():
                def lock_left():
                    if locked_by_item and device_locked() is not False:
                        note(f"{name} is left locked with its unlock notice open (or the tray's "
                             f"{unlock_label!r} row): unlock it through Lantern's dialog")
                cleanup(ok, ("stop lantern mcp", lambda: mcp and mcp.close()),
                        ("stop the notification monitor",
                         lambda: monitor and monitor.__exit__(None, None, None)),
                        ("say what the phone's lock is left at", lock_left))


ITEMS = [
    "session_starts_on_plug",
    "open_settings_creates_one_display",
    "second_open_focuses",
    "resize_reflows",
    "close_quits",
    "app_exit_closes_window",
    "daemon_kill_restores_phone",
    "usb_yank",
    "companion_linked",
    "catalogue_tracks_phone",
    "title_is_label",
    "ime_unicode_text",
    "clipboard_both_ways",
    "usb_yank_restores_keyboard",
    "phones_keep_their_entries",
    "not_on_this_phone_notice",
    "clipboard_setting_off",
    "keyboard_setting_off",
    "disconnect_and_connect",
    "tray_menu",
    "unlock_prompt",
    "swipe_phone_never_prompts",
    "per_phone_folders",
    "autoconnect_on_remembers_off",
    "autoconnect_off_asks_on_plug",
    "connect_from_entry_opens_app",
    "unlock_prompt_at_connect",
    "two_phones_live",
    "clipboard_fans_out",
    "one_phone_failure_isolated",
    "unplug_one_keeps_other",
    "lock_one_keeps_other",
    "replug_keeps_requested_app",
    "notices_close_on_quit",
    "adb_found_without_path",
    "poisoned_ime_original_heals",
    "keyboard_change_is_logged",
    "notification_access_granted",
    "remove_takes_access_back",
    "phone_notification_shows",
    "notification_click_opens_its_app",
    "notification_real_click",
    "saved_pin_unlocks",
    "agent_reads_settings_tree",
    "agent_taps_and_goes_back",
    "agent_types_into_test_screen",
    "his_input_pauses_the_agent",
    "agent_open_takes_no_focus",
    "ui_automation_in_use_by_another_tool",
    "agent_types_while_his_window_is_focused",
    "agent_clipboard",
    "agent_notifications",
    "agent_unlock_when_unlocked",
    "agent_unlock_pin_phone",
    "window_sound_reaches_the_pc",
    "window_microphone_only_while_recording",
    "window_audio_settings_off",
    "agent_window_gets_no_audio",
    "helper_kill_leaves_no_audio_rule",
    "audio_rule_limit_is_reported",
]
# Plan 8a: the items that act as an AI agent through `lantern mcp` and open windows through
# agent_open's records (all automatic); Plan 8b's 51 and 52 too (53 and 54 open no window), and
# window audio's 58.
AGENT_ITEMS = {"agent_reads_settings_tree", "agent_taps_and_goes_back",
               "agent_types_into_test_screen", "his_input_pauses_the_agent",
               "agent_open_takes_no_focus", "ui_automation_in_use_by_another_tool",
               "agent_types_while_his_window_is_focused", "agent_clipboard",
               "agent_notifications", "agent_window_gets_no_audio"}
# Window audio (55-60, all automatic): each runs inside an AudioRig; the final cleanup and the
# preflight remove what a killed run left of it (audio_phone_leftovers before their lanternd
# restart, audio_pc_leftovers after it).
AUDIO_ITEMS = {"window_sound_reaches_the_pc", "window_microphone_only_while_recording",
               "window_audio_settings_off", "agent_window_gets_no_audio",
               "helper_kill_leaves_no_audio_rule", "audio_rule_limit_is_reported"}
# Run only when named in --only: they undo something the default run must not (39 removes and
# re-sets up SERIAL).
EXPLICIT = {"remove_takes_access_back"}
# Need a person: pull the cable (8, 14, 24, 25, 31, 33), type the phone's PIN (21, 27, 32, 43,
# 54), click Connect (26, 33) or click a phone notification (42).
MANUAL = {"usb_yank", "usb_yank_restores_keyboard", "unlock_prompt",
          "autoconnect_on_remembers_off", "autoconnect_off_asks_on_plug",
          "connect_from_entry_opens_app", "unlock_prompt_at_connect", "unplug_one_keeps_other",
          "lock_one_keeps_other", "replug_keeps_requested_app", "notification_real_click",
          "saved_pin_unlocks", "agent_unlock_pin_phone"}
# Run only with --pair (inside `two_phones`); a --pair run selects only these.
PAIR = {"two_phones_live", "clipboard_fans_out", "one_phone_failure_isolated",
        "unplug_one_keeps_other", "lock_one_keeps_other"}
# The person's steps for every manual item, in order: printed for every selected manual item
# before any item runs, and again (`>>>`) when the item starts. He does them at his pace; every
# wait observes its edge for up to MANUAL_WAIT.
STEPS = {
    "usb_yank": [
        f"When item 8 prints '>>> Pull {SERIAL}'s USB cable now' (its screen is off by "
        "then), pull the cable.",
        "Keep it out at least 15 s, then plug it back in.",
        "Nothing to answer: the suite reads the panel restore from the phone's log.",
    ],
    "usb_yank_restores_keyboard": [
        f"When item 14 prints '>>> Pull {SERIAL}'s USB cable now', pull the cable.",
        "Keep it out at least 15 s, then plug it back in.",
    ],
    "unlock_prompt": [
        "Keep the Motorola (ZD222LMDFV) at hand; the suite locks it and copies on the PC.",
        "When 'Unlock your <phone>' shows, click 'Enter PIN…' and type the phone's PIN.",
        "When it shows again, click 'Enter PIN…' and type a WRONG PIN.",
        "On 'That PIN didn't unlock', click 'Try again' and type the right PIN.",
    ],
    "autoconnect_on_remembers_off": [
        f"When item 24 prints '>>> Pull {SERIAL}'s USB cable', pull it, wait 5 s, plug it "
        "back in.",
        "About 30 s later it asks again: pull, wait 5 s, plug back in.",
    ],
    "autoconnect_off_asks_on_plug": [
        f"When item 25 prints '>>> Pull {SERIAL}'s USB cable', pull it, wait 5 s, plug it "
        "back in.",
        "Leave the '<phone> is plugged in' notice alone: the suite connects through the tray.",
    ],
    "connect_from_entry_opens_app": [
        "When 'Connect your <phone>' shows, click Connect on it.",
        "Leave the Settings window that opens alone: the suite closes it.",
    ],
    "unlock_prompt_at_connect": [
        "Leave the Motorola locked (the suite locks it).",
        "When 'Unlock your edge 50 pro' shows, click Enter PIN… and type the PIN.",
        "Then leave the phone alone for 5 minutes.",
    ],
    "unplug_one_keeps_other": [
        "Pull the Xiaomi's cable and keep it out for at least 15 s.",
        "Plug it back in.",
    ],
    "lock_one_keeps_other": [
        "When 'Unlock your edge 50 pro' shows, click Enter PIN… and type the PIN.",
    ],
    "replug_keeps_requested_app": [
        "Pull the Xiaomi's cable.",
        "When 'Connect your Xiaomi 11T Pro' shows, plug the phone in.",
        "On 'Xiaomi 11T Pro is plugged in', click Connect.",
    ],
    "notification_real_click": [
        "Leave every 'Lantern test …' popup of items 40 and 41 alone: they close by themselves "
        "(a click there makes those items fail).",
        "Only when item 42 prints '>>> Click the notification 'Lantern test 42 …' now', click "
        "that one notification once: in its popup or, if the popup has gone, in the "
        "notification history (bell in the tray).",
        "When it prints '>>> Let 'Lantern test 42 …' close by itself', wait until that popup "
        "has gone, then open the notification history (bell in the tray) and click it there.",
    ],
    "saved_pin_unlocks": [
        "Keep the Motorola (ZD222LMDFV) at hand and unlocked; the suite switches its "
        "\"Remember <phone>'s PIN\" row on, locks the phone and copies on the PC. Once the "
        "suite locks it, don't unlock it on the phone: only through Lantern's dialog.",
        "Type the PIN once, only when item 43's step 2 prints '>>> Click 'Enter PIN…'': click "
        "'Enter PIN…' on 'Unlock your <phone>' (the dialog says 'Lantern will remember it'). "
        "If its popup has gone, it is in the notification history (bell in the tray), or use "
        "the tray's 'Unlock <phone>…' row; a dismissed notice is not detected.",
        "After a mistyped PIN nothing is saved: click 'Try again' on 'That PIN didn't unlock "
        "<phone>' and the dialog comes again; each mistype counts toward the phone's lockout, "
        "as in item 21.",
        "Then leave the phone alone until item 43 ends (steps 3 and 4): Lantern unlocks it by "
        "itself twice (once after a lanternd restart); don't unlock it yourself.",
        "Nothing to answer: the suite reads the journal, the phone and KDE Wallet's item count.",
    ],
    "agent_unlock_pin_phone": [
        "PIN entries: a passing run takes exactly one (yours, in Lantern's dialog, step 6), and "
        "each mistyped PIN one more (each counts toward the phone's lockout). If the item ends "
        "before step 6 (a failure, or a click on Enter PIN… in step 5a) the Motorola stays "
        "locked: that is one more entry to unlock the Motorola (through Lantern's dialog). "
        "Each re-run of item 54 costs one more.",
        "Keep the Motorola (ZD222LMDFV) at hand and unlocked; \"Remember <phone>'s PIN\" off. An "
        "agent (the suite, through lantern mcp) locks it and asks Lantern to unlock it; don't "
        "copy on the PC during item 54, and don't unlock the phone by hand: only through "
        "Lantern's dialog (an unlock by hand ends the item).",
        "When item 54 prints '>>> Dismiss 'Unlock your <phone>' now', close that popup with its "
        "× (or, once it has gone, remove it from the notification history, bell in the tray). "
        "Don't click Enter PIN… on it.",
        "When item 54 prints '>>> Click 'Unlock <phone>…' in Lantern's tray menu', click that "
        "row (its notice was dismissed), click Enter PIN… if asked and type the PIN once. A "
        "mistyped PIN counts toward the phone's lockout; 'Try again' on \"That PIN didn't unlock "
        "<phone>\" brings the dialog back.",
        "Nothing to answer: the suite reads the phone's log, its lock and Lantern's notices.",
    ],
}


def default_items(manual, pair):
    """The items a run without --only selects: no EXPLICIT item, manual items only with
    `manual`, and the PAIR items exactly when `pair`."""
    return [i for i in ITEMS if (manual or i not in MANUAL) and i not in EXPLICIT
            and (i in PAIR) == pair]


def chosen_items(only):
    """The items `--only` names (by number or name), in item order."""
    return [i for n, i in enumerate(ITEMS, 1) if i in only or str(n) in only]


def manual_plan(items):
    """The steps of every manual item in `items`: one header line per item, then its
    numbered steps. Non-manual items add nothing."""
    out = []
    for name in items:
        if name not in MANUAL:
            continue
        out.append(f"[{ITEMS.index(name) + 1}] {name}:")
        out += [f"    {n}. {step}" for n, step in enumerate(STEPS[name], 1)]
    return out


def desktop_locked():
    """True if the graphical login session is locked (it then sends windows no frames)."""
    try:
        for sid in sh("loginctl", "list-sessions", "--no-legend").split("\n"):
            if sid.split():
                props = sh("loginctl", "show-session", sid.split()[0], "-p", "Type",
                           "-p", "LockedHint")
                if "Type=wayland" in props and "LockedHint=yes" in props:
                    return True
    except Fail:
        pass
    return False


def permission_plan(originals, attached, safe):
    """--restore-permissions: per recorded phone (in order) what to do: "revoke" (not granted
    before), "clear" (granted before: leave it, drop the entry), "refuse" (lanternd may start a
    session on it by itself: touch nothing), "absent" (not attached: leave the entry). `safe`:
    the attached phones `revoke_allowed` passed."""
    plan = []
    for serial, granted in originals.items():
        if serial not in attached:
            plan.append((serial, "absent"))
        elif serial not in safe:
            plan.append((serial, "refuse"))
        else:
            plan.append((serial, "clear" if granted else "revoke"))
    return plan


NOT_RUNNING = "lanternd not running"
# `phones[].state` (proto PhoneState::Off) of a phone that is plugged in and switched off in
# Lantern: what the tray's Disconnect leaves (daemon `Command::Disconnect` sets `off`, and only
# his Connect clears it).
DISCONNECTED_STATE = "off"


NOT_LISTED = "not listed"
PROC = Path("/proc")


def real_runtime_dir():
    """The user's own runtime directory, from the uid (a shell may carry another agent's
    scratch XDG_RUNTIME_DIR, under which lanternd's socket never answers)."""
    return Path(f"/run/user/{os.getuid()}")


def lanternd_pids(proc=None):
    """This user's lanternd processes in `proc` (default PROC), sorted: as lanternd.service
    starts it (`ExecStart=%h/.local/bin/lantern daemon`), argv[0] named `lantern` and argv[1]
    `daemon`, real uid ours. A process that exits meanwhile is skipped; raises OSError when
    `proc` can't be listed or a process's files can't be read otherwise."""
    uid, found = os.getuid(), []
    for d in (proc or PROC).iterdir():
        if not d.name.isdigit():
            continue
        try:
            status_text = (d / "status").read_text(errors="replace")
            m = re.search(r"(?m)^Uid:\s+(\d+)", status_text)
            if not m or int(m.group(1)) != uid:
                continue
            argv = [a.decode(errors="replace") for a in (d / "cmdline").read_bytes().split(b"\0")
                    if a]
        except (FileNotFoundError, ProcessLookupError):
            continue  # it exited meanwhile
        if len(argv) >= 2 and Path(argv[0]).name == "lantern" and argv[1] == "daemon":
            found.append(int(d.name))
    return sorted(found)


def daemon_phone_state(serial):
    """What lanternd reports of `serial` for --restore-permissions: the phone's
    `phones[].state`, NOT_LISTED, NOT_RUNNING, or "unreadable (<why>)". `lantern status` is
    asked through the socket under the user's real runtime directory (`real_runtime_dir`), and
    /proc is read for this user's lanternd (`lanternd_pids`). NOT_RUNNING only when both say so
    (the socket does not answer and no such process runs); when they disagree, or either can't
    be read, the result is "unreadable (<why>)", which refuses."""
    rt = real_runtime_dir()
    try:
        r = subprocess.run([LANTERN, "status"], capture_output=True, text=True, timeout=10,
                           env=dict(os.environ, XDG_RUNTIME_DIR=str(rt)))
    except OSError as e:
        return f"unreadable ({e})"
    except subprocess.TimeoutExpired:
        return "unreadable (no answer within 10 s)"
    try:
        pids = lanternd_pids()
    except OSError as e:
        return f"unreadable (cannot read {PROC} for a lanternd process: {e})"
    if r.returncode != 0:
        if "lanternd is not running" in r.stderr:
            if pids:
                return (f"unreadable (its socket under {rt} does not answer, but lanternd runs: "
                        f"pid {', '.join(map(str, pids))})")
            return NOT_RUNNING
        return f"unreadable (lantern status -> {r.returncode})"
    if not pids:
        return (f"unreadable (lanternd answers under {rt}, but no lanternd process of this user "
                "was found)")
    try:
        st = json.loads(r.stdout)
    except ValueError:
        return "unreadable (not JSON)"
    # lanternd leaves out an empty `phones` list: then it lists no phone.
    if not isinstance(st, dict) or not isinstance(st.get("phones", []), list):
        return "unreadable (no phones list)"
    for phone in st.get("phones", []):
        if isinstance(phone, dict) and phone.get("serial") == serial:
            return str(phone.get("state"))
    return NOT_LISTED


def refusal(view):
    """Why --restore-permissions refuses a phone lanternd reports as `view`, and what to do."""
    if view == NOT_LISTED:
        return ("lanternd is running and does not list this phone (it serves other phones "
                "only), so it can't be disconnected there; stop lanternd (`systemctl --user stop "
                "lanternd`) and run this again.")
    if view.startswith("unreadable"):
        return (f"cannot tell whether lanternd may start a session on it: {view} (a revoke kills "
                "the companion).")
    return (f"lanternd reports it {view} (a revoke kills the companion); disconnect it in the "
            "tray first.")


def revoke_allowed(view):
    """A revoke kills the companion's process: allowed only while lanternd will not start a
    session on the phone without his action (`view` from `daemon_phone_state`): lanternd does
    not answer on its socket, or lists the phone as disconnected (`off`). Any other state,
    unknown or unreadable, refuses."""
    return view in (NOT_RUNNING, DISCONNECTED_STATE)


def read_suite_state(path):
    """(state, None) from the suite's state file at `path` ({} when there is none), or (None,
    why) when it can't be used: unreadable, not JSON, not a JSON object, or its
    `post_notifications` is not an object of true/false."""
    try:
        text = path.read_text()
    except FileNotFoundError:
        return {}, None
    except OSError as e:
        return None, f"unreadable ({e.strerror or e})"
    try:
        state = json.loads(text)
    except ValueError as e:
        return None, f"not JSON ({e})"
    if not isinstance(state, dict):
        return None, "not a JSON object"
    originals = state.get("post_notifications", {})
    if not isinstance(originals, dict):
        return None, "post_notifications is not a JSON object"
    bad = [s for s, g in originals.items() if not isinstance(g, bool)]
    if bad:
        return None, f"post_notifications: {', '.join(bad)} not true/false"
    return state, None


def restore_permissions():
    """--restore-permissions (the run sheet's final restore): puts back POST_NOTIFICATIONS as
    the suite's state file recorded it before the first grant. A revoke kills the companion's
    process, so it is made on an attached phone only while lanternd will not start a session
    there without his action (`revoke_allowed`), checked again right before the revoke (a phone
    whose state changed meanwhile is skipped); there it revokes only where the permission was
    not granted before, then clears the phone's entry. Any other phone is refused, nothing
    touched. A state file it can't use, or a failing `adb devices`: one line, nothing touched.
    Returns 0 when every entry was done."""
    path = suite_state_file()
    print(f"suite state file: {path}", flush=True)
    state, why = read_suite_state(path)
    if state is None:
        print(f"cannot use the suite state file: {why}; nothing touched", flush=True)
        return 1
    originals = dict(state.get("post_notifications", {}))
    print(f"POST_NOTIFICATIONS originals recorded: {len(originals)}" + "".join(
        f"\n  {s}: {'granted' if g else 'not granted'} before the suite" for s, g in
        originals.items()), flush=True)
    try:
        attached = {s for s in originals if adb_state(s) == "device"}
    except (Fail, OSError, subprocess.TimeoutExpired) as e:  # failing, missing, hung
        print(f"adb devices failed: {' '.join(str(e).split())}; nothing touched", flush=True)
        return 1
    views = {s: daemon_phone_state(s) for s in originals if s in attached}
    safe = {s for s, v in views.items() if revoke_allowed(v)}
    rc, changed = 0, False
    for serial, action in permission_plan(originals, attached, safe):
        if action == "absent":
            print(f"{serial}: not attached; entry kept", flush=True)
            rc = 1
            continue
        if action == "refuse":
            print(f"{serial}: REFUSED: {refusal(views[serial])} Nothing touched.", flush=True)
            rc = 1
            continue
        if action == "revoke":
            now = daemon_phone_state(serial)
            if not revoke_allowed(now):
                print(f"{serial}: SKIPPED: lanternd now reports it {now}; nothing touched, "
                      "entry kept", flush=True)
                rc = 1
                continue
            try:
                adb("shell", "pm", "revoke", "--user", "0", COMPANION, POST_NOTIFICATIONS,
                    serial=serial)
            except Exception as e:
                print(f"{serial}: revoke failed: {e}; entry kept", flush=True)
                rc = 1
                continue
            print(f"{serial}: {POST_NOTIFICATIONS} revoked (not granted before)", flush=True)
        else:
            print(f"{serial}: granted before; left granted", flush=True)
        del originals[serial]
        changed = True
    if changed:
        state["post_notifications"] = originals
        write_suite_state(path, state)
        print(f"entries left: {len(originals)}", flush=True)
    return rc


def manual_numbers():
    """The MANUAL items' numbers as ranges, e.g. `8, 14, 24-27`."""
    nums = sorted(ITEMS.index(i) + 1 for i in MANUAL)
    out, start = [], None
    for k, n in enumerate(nums):
        if start is None:
            start = n
        if k + 1 == len(nums) or nums[k + 1] != n + 1:
            out.append(str(start) if start == n else f"{start}-{n}")
            start = None
    return ", ".join(out)


LOCKED_WARNING = ("WARNING: the Plasma session is locked; windows get no frames, so the window "
                  "items (4-6, 12, 13, 17, 22, 28-32) cannot pass, and items 40-42 get no "
                  "notification popups (42 refuses); item 43 refuses, and so do 48, 50, 52, 54 "
                  "and 47 (47 not with --nested). Unlock it or use --nested (40-43, 48, 50, 52 "
                  "and 54 refuse --nested).")


class _Quiet:
    """stdout or stderr once the cleanup has begun: a write or flush that fails (a closed
    terminal, a dead `tee`) is swallowed, so no print can stop a restore step."""

    def __init__(self, stream):
        self._stream = stream

    def write(self, text):
        try:
            return self._stream.write(text)
        except (OSError, ValueError):
            return len(text)

    def flush(self):
        try:
            self._stream.flush()
        except (OSError, ValueError):
            pass

    def __getattr__(self, name):
        return getattr(self._stream, name)


# Cleanup blocks running now (`cleanup_block`), and the SIGTERM/SIGHUP that arrived while one
# ran (held until the outermost one has finished). Touched only by `cleanup_block` and the
# handler `install_signal_handlers` installs.
CLEANUP_DEPTH = 0
HELD_SIGNAL = None


class cleanup_block:
    """Every cleanup block (an item's `finally`, `cleanup()`, every `__exit__`, an `except
    BaseException` that puts things back, the final cleanup) runs inside this. A SIGTERM or
    SIGHUP that arrives meanwhile is held (the handler records it and returns) and acted on
    when the outermost running block has finished, as if it had arrived then: the run
    aborts (KeyboardInterrupt) and the final cleanup runs. `final=True` (the final cleanup):
    a held signal is dropped. SIGINT is not held."""

    def __init__(self, final=False):
        self.final = final

    def __enter__(self):
        global CLEANUP_DEPTH
        CLEANUP_DEPTH += 1
        return self

    def __exit__(self, *exc):
        global CLEANUP_DEPTH, HELD_SIGNAL
        CLEANUP_DEPTH -= 1
        if CLEANUP_DEPTH == 0 and HELD_SIGNAL is not None:
            signum, HELD_SIGNAL = HELD_SIGNAL, None
            if not self.final:
                raise KeyboardInterrupt(f"signal {signum}")
        return False


def enter_cleanup():
    """Entering the cleanup (from an exception, the normal end or the signal handler): for the
    rest of the process SIGTERM and SIGHUP are ignored (a second one can neither interrupt a
    running cleanup nor start another) and failing writes to stdout and stderr are swallowed.
    SIGINT keeps its behaviour."""
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, signal.SIG_IGN)
    for name in ("stdout", "stderr"):
        stream = getattr(sys, name)
        if not isinstance(stream, _Quiet):
            setattr(sys, name, _Quiet(stream))


def install_signal_handlers():
    """SIGTERM and SIGHUP (a killed run, a closed terminal) unwind like Ctrl-C: every `finally`
    runs, so the systemd user environment (LANTERN_SERIAL, a test seam) is put back. The first
    one enters the cleanup (`enter_cleanup`). While a cleanup block runs it is held
    (`cleanup_block`) and acted on when the outermost block has finished; otherwise it unwinds
    at once."""
    def unwind(signum, frame):
        global HELD_SIGNAL
        enter_cleanup()
        if CLEANUP_DEPTH > 0:
            if HELD_SIGNAL is None:
                HELD_SIGNAL = signum
            return
        raise KeyboardInterrupt(f"signal {signum}")
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, unwind)


def final_cleanup(items, previous, running=False):
    """The suite's final cleanup (main's `finally`), entered from an exception, the normal end
    or a signal (`enter_cleanup` first: no failing print and no second SIGTERM/SIGHUP can stop
    it; a signal held meanwhile is dropped). `items` are the run's items, `previous`
    LANTERN_SERIAL's value before the run, `running` whether lanternd was active then: it ends
    active again whenever it was (also with LANTERN_SERIAL already pinned to SERIAL), and with
    no test seam left in the systemd user environment."""
    with cleanup_block(final=True):
        enter_cleanup()
        # Whatever happened (including Ctrl-C), no `lantern open` process outlives the suite, the
        # nested session is stopped and the test screen is disabled; each step is guarded so a
        # failing one never skips the next.
        for w in Window.every:
            try:
                w.kill()
            except Exception as e:
                print(f"WARNING: could not stop a {w.pkg} window: {e}", flush=True)
        if NESTED:
            try:
                NESTED.stop()
            except Exception as e:
                print(f"WARNING: nested KWin stop failed: {e}", flush=True)
                shutil.rmtree(NESTED.home, ignore_errors=True)
        if not NESTED and {"notification_click_opens_its_app",
                           "notification_real_click"} & set(items):
            try:
                close_click_windows()
            except Exception as e:
                print(f"WARNING: could not close the click-opened windows: {e}", flush=True)
        try:
            for line in heal_agent_leftovers():
                print(f"WARNING: {line}", flush=True)
        except Exception as e:
            print(f"WARNING: could not check what the agent items owe: {e}", flush=True)
        if AGENT_ITEMS & set(items):
            # Item 49's holder never outlives the run (by pid, only those it started), and
            # no window lanternd opened for an agent item stays open.
            try:
                stop_holders()
            except Exception as e:
                print(f"WARNING: could not stop item 49's uiautomator: {e}", flush=True)
            try:
                stop_agent_windows()
            except Exception as e:
                print(f"WARNING: could not stop the agent-opened windows: {e}", flush=True)
        if {"catalogue_tracks_phone", "ime_unicode_text", "clipboard_both_ways",
            "clipboard_setting_off", "unlock_prompt", "swipe_phone_never_prompts",
            "phone_notification_shows", "notification_click_opens_its_app",
            "notification_real_click", "saved_pin_unlocks", "agent_types_into_test_screen",
            "his_input_pauses_the_agent", "agent_types_while_his_window_is_focused",
            "agent_clipboard", "agent_notifications"} & set(items):
            # The test screen is never left enabled; the suite's own test notifications are
            # cancelled first (only possible while it is enabled).
            left = final_notif_cleanup(POSTED.get(SERIAL, set()),
                                       enable=lambda: test_activity(True),
                                       cancel=lambda i: test_notify("cancel", i),
                                       disable=lambda: test_activity(False))
            if left:
                print(f"WARNING: test notification(s) {left} could not be removed from "
                      f"{SERIAL}'s notification shade", flush=True)
        if "saved_pin_unlocks" in items:
            # Item 43 switched "Remember <phone>'s PIN" on and never saw it off again: off now,
            # and say exactly what is left if anything is.
            try:
                for line in saved_pin_backstop():
                    print(f"WARNING: {line}", flush=True)
            except Exception as e:
                print(f"WARNING: item 43's backstop failed: {e}", flush=True)
        if "clipboard_fans_out" in items and OTHER:
            for phone in (SERIAL, OTHER):
                try:  # item 29 opens both phones' test screens
                    test_activity(False, phone)
                except Exception as e:
                    print(f"WARNING: could not disable {phone}'s test screen: {e}", flush=True)
        if AUDIO_ITEMS & set(items):
            # M3: the test apps and the cap file go before lanternd's restart below.
            try:
                for line in audio_phone_leftovers():
                    print(f"WARNING: {line} (a cleanup that should have removed it did not "
                          "finish)", flush=True)
            except Exception as e:
                print(f"WARNING: could not check what the audio items left on the phone: {e}",
                      flush=True)
        # No test seam outlives the run, whichever block that should have removed it was cut.
        seams = []
        try:
            seams = [k for k in TEST_SEAMS if k in systemd_env()]
            if seams:
                print(f"WARNING: removing {', '.join(seams)} from the systemd user environment "
                      "(a cleanup that should have removed it did not finish)", flush=True)
                systemctl("unset-environment", *seams)
        except Exception as e:
            print(f"WARNING: could not check or remove the test seams: {e}", flush=True)
        if previous != SERIAL:
            # lanternd's environment as it was before the run, each step guarded.
            try:
                if previous is None:
                    systemctl("unset-environment", "LANTERN_SERIAL")
                else:
                    systemctl("set-environment", f"LANTERN_SERIAL={previous}")
            except Exception as e:
                print(f"WARNING: could not put back LANTERN_SERIAL: {e}", flush=True)
        if previous != SERIAL or seams:
            try:
                systemctl("restart", UNIT)
            except Exception as e:
                print(f"WARNING: could not restart {UNIT}: {e}", flush=True)
        elif running:
            # LANTERN_SERIAL was already pinned to SERIAL: nothing to put back, but a cut block
            # (a stopped lanternd in two_phones' exit) must not leave it stopped.
            try:
                if systemctl("is-active", UNIT, check_rc=False).strip() != "active":
                    systemctl("start", UNIT)
            except Exception as e:
                print(f"WARNING: could not start {UNIT}: {e}", flush=True)
        if AUDIO_ITEMS & set(items):
            # Last, with lanternd off the seams: no test module or FIFO directory outlives the
            # run, whichever rig exit was cut.
            try:
                for line in audio_pc_leftovers():
                    print(f"WARNING: {line} (a cleanup that should have removed it did not "
                          "finish)", flush=True)
            except Exception as e:
                print(f"WARNING: could not check what the audio items left: {e}", flush=True)


def run_item(fn):
    """Runs one item: (ok, why). ok True is a PASS; None a SKIP (Refused: ` (REFUSED: <why>)`,
    CannotJudge: ` (cannot judge: <why>)`), never a pass; False a FAIL (any other exception:
    the rest still run)."""
    try:
        fn()
        return True, ""
    except Refused as e:  # refused before it changed anything
        return None, f" (REFUSED: {e})"
    except CannotJudge as e:  # not a pass, not a product failure
        return None, f" (cannot judge: {e})"
    except Exception as e:
        return False, f": {type(e).__name__}: {e}"


def preflight(audio=False):
    """lanternd serves only SERIAL for the run, and no test seam a killed run left is active:
    removes any (with a WARNING), sets LANTERN_SERIAL, restarts lanternd when either changed.
    With `audio` (a window audio item selected) it also removes what a killed run left of an
    AudioRig (the test apps and the cap file before its restart, the test nodes and the FIFO
    directory after it) and says so. Any run first puts back a settings.toml that a killed item
    57 recorded in the suite's state file (`heal_settings`). Returns LANTERN_SERIAL's previous value, which the
    run puts back at the end."""
    env = systemd_env()
    previous = env.get("LANTERN_SERIAL")
    leftovers = [k for k in TEST_SEAMS if k in env]
    if leftovers:
        print(f"WARNING: removing {', '.join(leftovers)} from the systemd user environment "
              "(left by an earlier run that was killed)", flush=True)
        systemctl("unset-environment", *leftovers)
    try:
        for line in heal_settings():  # M7
            print(f"WARNING: {line}", flush=True)
    except Exception as e:
        print(f"WARNING: could not check the settings.toml record: {e}", flush=True)
    if audio:
        # M3: before the restart, so the new helper session reads no leftover cap.
        for line in audio_phone_leftovers():
            print(f"WARNING: {line} (left by an earlier run that was killed)", flush=True)
    if previous != SERIAL:
        systemctl("set-environment", f"LANTERN_SERIAL={SERIAL}")
    if leftovers or previous != SERIAL:
        systemctl("restart", UNIT)
    if audio:
        # After the restart: only a lanternd off the seams lets the test nodes go (M2).
        for line in audio_pc_leftovers():
            print(f"WARNING: {line} (left by an earlier run that was killed)", flush=True)
    return previous


def main():
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--manual", action="store_true",
                    help=f"also run items {manual_numbers()} (31-32 with --pair; USB "
                         "unplug/replug, typing the PIN, clicking Connect or a notification); "
                         "item 50 then waits for his click on his window instead of "
                         "activating it by script")
    ap.add_argument("--restore-permissions", action="store_true",
                    help="revoke the companion's POST_NOTIFICATIONS where the suite granted it "
                         "(phones attached and disconnected in the tray, or lanternd not "
                         "running), then exit")
    ap.add_argument("--state", action="store_true", help="print phone state + status and exit")
    ap.add_argument("--only", nargs="*", help="run only these items (numbers or names)")
    ap.add_argument("--nested", action="store_true",
                    default=os.environ.get("LANTERN_TEST_NESTED") == "1",
                    help="run test windows in a private headless KWin (for a locked desktop)")
    ap.add_argument("--nested-check", action="store_true",
                    help="start the private headless KWin and its bus, run one KWin script, "
                         "check the bus started nothing, stop it and exit (no phone)")
    ap.add_argument("--pair", action="store_true",
                    help="run only the two-phone items (SERIAL and OTHER: LANTERN_OTHER_SERIAL, "
                         "else the only other attached phone)")
    ap.add_argument("--signal", choices=["TERM", "KILL"], default="TERM",
                    help="item 7: TERM (clean stop, default) or KILL (no cleanup; systemd "
                         "restarts lanternd and its new session must drop the stale forward)")
    args = ap.parse_args()
    global KILL_SIGNAL, NESTED, MANUAL_RUN, OTHER
    KILL_SIGNAL = args.signal
    MANUAL_RUN = args.manual
    if args.nested_check:
        install_signal_handlers()  # a killed check still stops the nested KWin and its bus
        return nested_check()
    if args.restore_permissions:
        return restore_permissions()
    if args.state:
        try:
            st = status()
        except Fail as e:
            st = str(e)
        print(json.dumps({"status": st, "phone": phone_state()}, indent=1))
        return 0
    suite = Suite()
    items = default_items(args.manual, args.pair)
    if args.only:
        unknown = [o for o in args.only if o not in ITEMS
                   and not (o.isdigit() and 1 <= int(o) <= len(ITEMS))]
        if unknown:
            ap.error(f"unknown items {unknown}; items: " +
                     ", ".join(f"{n} {i}" for n, i in enumerate(ITEMS, 1)))
        chosen = chosen_items(args.only)
        dropped = [i for i in chosen if (i in PAIR) != args.pair]
        if dropped:
            ap.error(f"--only {', '.join(dropped)}: " +
                     ("not a two-phone item; run it without --pair" if args.pair else
                      "a two-phone item; run it with --pair"))
        items = chosen
    if args.pair:
        try:
            OTHER = OTHER or pick_other(sh("adb", "devices", timeout=10), SERIAL)
        except Fail as e:
            print(f"device_test: {e}", file=sys.stderr)
            return 2
    print(f"lantern device test: serial={SERIAL}" + (f" other={OTHER}" if args.pair else "") +
          f" binary={LANTERN} logs={LOG_DIR}", flush=True)
    plan = manual_plan(items)
    if plan:
        print("Steps for Sahaj (do them at your pace; each wait lasts up to "
              f"{MANUAL_WAIT} s):", flush=True)
        for line in plan:
            print(f"  {line}", flush=True)
    if not args.nested and desktop_locked():
        print(LOCKED_WARNING, flush=True)
    results = []
    # Preflight: lanternd serves only this phone for the run (other phones plugged in are
    # ignored); the previous value is put back at the end.
    install_signal_handlers()
    previous = systemd_env().get("LANTERN_SERIAL")
    running = systemctl("is-active", UNIT, check_rc=False).strip() == "active"
    try:
        # Inside the try: a failed set or restart is still put back by the `finally`.
        previous = preflight(audio=bool(AUDIO_ITEMS & set(items)))
        print(f"lanternd LANTERN_SERIAL={SERIAL} for this run", flush=True)
        if args.nested:
            NESTED = Nested()
            print(f"nested KWin: WAYLAND_DISPLAY={NESTED.socket_path} log={NESTED.log} "
                  f"config={NESTED.home}", flush=True)
        for name in items:
            idx = ITEMS.index(name) + 1
            print(f"[{idx}] {name}", flush=True)
            for n, step in enumerate(STEPS.get(name, []), 1):
                ask(f"{n}. {step}")
            t0 = time.monotonic()
            ok, why = run_item(getattr(suite, name))
            results.append(bool(ok))
            word = "SKIP" if ok is None else "PASS" if ok else "FAIL"
            print(f"{word} {idx} {name} ({time.monotonic() - t0:.1f} s){why}", flush=True)
            if not ok and suite.settings and suite.settings.p.poll() is None:
                # Close the Settings window a failed item left open (KWin close = quit the app),
                # then make sure its process is gone.
                try:
                    kwin_on(SETTINGS, CLOSE, "lantern_close")
                except Exception as e:
                    note(f"could not close Settings through KWin: {e}")
                suite.settings.kill()
    finally:
        # final=True: a signal held from here on is dropped (the final cleanup is the last
        # restore), so a passing run keeps its summary and exit code.
        with cleanup_block(final=True):
            final_cleanup(items, previous, running)

    if not args.manual and not args.only:
        for name in sorted(MANUAL - (set(ITEMS) - PAIR if args.pair else PAIR), key=ITEMS.index):
            print(f"SKIP {ITEMS.index(name) + 1} {name} (needs a person: run with --manual)")
    if not args.only and not args.pair:
        for name in sorted(EXPLICIT, key=ITEMS.index):
            print(f"SKIP {ITEMS.index(name) + 1} {name} (explicit: run with --only "
                  f"{ITEMS.index(name) + 1})")
    print(f"{sum(results)}/{len(results)} PASS", flush=True)
    return 0 if all(results) else 1


if __name__ == "__main__":
    sys.exit(main())
