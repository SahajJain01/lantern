#!/usr/bin/env python3
"""Run-sheet helper for the Plan 5 + Plan 6 device acceptance (docs/HANDOFF.md, "Plan 5 + Plan
6 device acceptance"). It records what the phones and the PC look like before the session, checks
them during it, and puts them back at the end.

    python3 tools/acc.py --dir <backup dir> record-pc        # step 1: start time, PC backup, unit
    python3 tools/acc.py --dir <backup dir> record 20e9318   # step 1: one phone, once
    python3 tools/acc.py --dir <backup dir> phones           # what lanternd lists now
    python3 tools/acc.py --dir <backup dir> run --log x.log -- python3 -u tools/device_test.py
    python3 tools/acc.py --dir <backup dir> saved-pins ZD222LMDFV  # Plan 7: wallet item counts

Plan 7 (docs/HANDOFF.md, "Plan 7 device acceptance"): `saved-pins` resolves KDE Wallet's
default collection (`ReadAlias`), reads its `Locked` property first and searches only an open
wallet, never starting the service
(`SearchItems`, counting the item paths it answers: never a path, a label or a secret printed,
never `GetSecret`, never a monitor of the Secret Service); `journal pin` prints lanternd's
saved-PIN lines (serial, the fixed phrase and its ok/reason/why/count/on fields) and whether an
automatic attempt is in flight; `flags` also shows `remember_pin` and `pin_rejected`.

The backup directory comes from --dir or LANTERN_ACC_DIR; without one the tool refuses. It must
be outside the repository: the records name his keyboards and his notification listeners.

Rules it keeps (each has a self-test in tools/test_acc.py):
- Every check prints a result word for both outcomes and exits non-zero on the bad one; a fact
  that can't be read (adb error, unparsable `lantern status`) is the bad outcome (UNKNOWN).
- Read-only subcommands issue no write to a phone, to lanternd or to the unit.
- A phone value goes to the phone in one `adb shell` argument, quoted for the phone's shell, and
  every write is followed by a read-back of the whole value (`OK` or `MISMATCH`).
- No phone setting is written while a session is live on that phone (a helper process or a
  session journal on the phone, or lanternd serving it); the guard is checked again right
  before each write.
- The restore target of every phone setting is his value from step 1, never Lantern's: the
  Lantern keyboard is stripped from the recorded list and is never written back.
- Step 1's records are never overwritten: run again, `record-pc` and `record` refuse.
- Per-phone choice: the restore never runs `lantern connect` for a phone step 1 did not find
  live; where step 1's state can't be reached it leaves the less-connected state and prints the
  one action that gets it back.
- Step 1 records a phone only while lanternd and the phone agree on whether a session is live,
  and checks that again after its reads; otherwise it records nothing (NOT RELEASED).
- Privacy: no notification title or text is printed or stored; of a `user=10` journal line only
  that it appeared and its time. Keyboard ids and package names are never printed (counts,
  same/differs and the backup file's path); they stay in the backup files.
- Every failure ends in a result word (UNKNOWN, REFUSED, ...), never a traceback.

Every process it starts gets a clean environment: no XDG_*_HOME, no LANTERN_* variable, and the
user's own XDG_RUNTIME_DIR and session bus (a shell may carry another tool's scratch exports). It
refuses to start at all (BAD ENV) when HOME is not the user's own home or when a scratch, stub or
fake directory comes first on PATH: its `adb` and `lantern` would then be stand-ins.
Device facts it relies on: the helper's session journal is /data/local/tmp/lantern-session.json
(`{"v":2,"entries":[{"ns","key","orig","set"}]}`, `orig` null = the key was absent); the device
records are ~/.local/state/lantern/devices/<serial>.json (`off`, `live`, `notif_access`).
"""
import argparse
import json
import os
import pwd
import re
import shlex
import subprocess
import sys
import tarfile
import time
from datetime import datetime
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
IME = "dev.lantern.companion/.LanternIme"
COMPANION = "dev.lantern.companion"
LISTENERS = ("dev.lantern.companion/.Notifs", "dev.lantern.companion/dev.lantern.companion.Notifs")
JOURNAL = "/data/local/tmp/lantern-session.json"
STAY = ("global", "stay_on_while_plugged_in")
DEFAULT_IME = ("secure", "default_input_method")
ENABLED_IMES = ("secure", "enabled_input_methods")
KEYS = (STAY, DEFAULT_IME, ENABLED_IMES)
# lanternd's phone states (proto PhoneState) in which a session is live or due on the phone.
LIVE = ("ready", "starting", "retrying", "reconnecting")
BUSY = LIVE + ("undoing",)
BACKUP = (".local/share/applications", ".local/share/desktop-directories", ".config/menus",
          ".local/state/lantern", ".local/state/lantern-device-test", ".config/lantern",
          ".local/share/lantern/icons", ".config/plasma-org.kde.plasma.desktop-appletsrc")
TOML = ".config/lantern/settings.toml"
SUITE_STATE = ".local/state/lantern-device-test/state.json"
END = "END-OF-ACC"  # the last line of every phone read: its absence means the read failed
XDG_HOMES = ("XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME")
ANSI = re.compile(r"\x1b\[[0-9;]*m")
PROC = Path("/proc")
POLL = 2.0  # seconds between polls of a wait
UNIT_STATES = ("active", "inactive", "failed", "activating", "deactivating", "reloading")
ENABLED_STATES = ("enabled", "disabled", "static", "masked", "linked", "enabled-runtime",
                  "linked-runtime", "masked-runtime", "indirect", "generated", "transient",
                  "alias")
# Lines of `lantern undo-setup` that mean a phone step ran.
PHONE_STEP = ("helper --forget:", "notifications:", "companion:")

DIR = None  # the backup directory (main sets it)


class Unknown(Exception):
    """A fact that couldn't be read: the command prints UNKNOWN and exits 2."""


class Refused(Exception):
    """A guard or a precondition doesn't hold: the command prints REFUSED and exits 2."""


def home():
    return Path.home()


SYSTEM_DIRS = ("/usr/local/sbin", "/usr/local/bin", "/usr/sbin", "/usr/bin", "/sbin", "/bin")


def env_problems():
    """Why this shell can't be trusted to reach his real phones and lanternd: HOME isn't the
    user's own home, or a scratch, stub or fake directory (a path component named `scratch`, or
    starting with `stub` or `fake`, as an agent's scratch area or a test's stand-ins are) comes
    before the system directories on PATH, where `adb` and `lantern` would be found first."""
    out = []
    real = pwd.getpwuid(os.getuid()).pw_dir
    h = os.environ.get("HOME")
    if h is not None and os.path.realpath(h) != os.path.realpath(real):
        out.append(f"HOME={h} is not your home ({real}): unset HOME, or set it to {real}")
    entries = os.environ.get("PATH", "").split(":")
    first_sys = next((i for i, e in enumerate(entries) if e.rstrip("/") in SYSTEM_DIRS),
                     len(entries))
    for e in entries[:first_sys]:
        parts = Path(e).parts
        if "scratch" in parts or any(p.startswith(("stub", "fake")) for p in parts):
            out.append(f"PATH entry {e} (a scratch, stub or fake directory) comes before the "
                       "system directories: remove it from PATH")
    return out


def clean_env():
    """The environment for every process this tool starts: the user's real session (runtime
    dir and bus from the uid), no scratch XDG_*_HOME and no LANTERN_* variable."""
    env = {k: v for k, v in os.environ.items()
           if k not in XDG_HOMES and not k.startswith("LANTERN_")}
    rt = f"/run/user/{os.getuid()}"
    env.update(XDG_RUNTIME_DIR=rt, DBUS_SESSION_BUS_ADDRESS=f"unix:path={rt}/bus")
    return env


def run(*argv, timeout=30):
    """(exit code, stdout, stderr); the code is None when argv could not run in time."""
    try:
        r = subprocess.run(list(argv), capture_output=True, text=True, timeout=timeout,
                           env=clean_env())
    except (OSError, subprocess.TimeoutExpired) as e:
        return None, "", " ".join(str(e).split())
    return r.returncode, r.stdout.replace("\r", ""), r.stderr.replace("\r", "")


def first(text, default):
    lines = [l for l in str(text).strip().splitlines() if l.strip()]
    return lines[0].strip() if lines else str(default)


def q(value):
    """`value` as one word for the phone's sh (POSIX single quotes)."""
    return shlex.quote(value)


def shell(serial, command, timeout=30):
    """`adb -s SERIAL shell COMMAND`, COMMAND one argument: adb joins its arguments into one
    command line and the phone's sh parses it, so every value in it is quoted with `q`."""
    return run("adb", "-s", serial, "shell", command, timeout=timeout)


def shell_read(serial, command, what):
    """Runs `COMMAND && echo END` on the phone; its output without the END line. Unknown when
    adb fails or END is missing (the command failed or the output was cut)."""
    code, out, err = shell(serial, f"{command} && echo {END}")
    if code != 0 or not (out.endswith(f"{END}\n") or out.endswith(END)):
        raise Unknown(f"{serial}: {what}: {first(err, f'adb exit {code}')}")
    body = out[:out.rfind(END)]
    return body[:-1] if body.endswith("\n") else body


def read_setting(serial, ns, key):
    """The setting's whole value as `settings get` prints it (`null` when absent)."""
    return shell_read(serial, f"settings get {ns} {key}", f"settings get {ns} {key}")


def read3(serial):
    return {key: read_setting(serial, ns, key) for ns, key in KEYS}


def clean(imes):
    """(the enabled-keyboards list without Lantern's keyboard, whether it held it)."""
    if imes == "null":
        return imes, False
    parts = [e for e in imes.split(":") if e]
    kept = [e for e in parts if e.split(";", 1)[0] != IME]
    return ":".join(kept), len(kept) != len(parts)


def holds_lantern(key, value):
    if key == ENABLED_IMES[1]:
        return clean(value)[1]
    return key == DEFAULT_IME[1] and value == IME


# ---- lanternd, the unit, the device records ---------------------------------------------------

NOT_RUNNING = "lanternd not running"


def status():
    """({serial: phone}, None) from `lantern status`; (None, NOT_RUNNING) when its socket doesn't
    answer and no lanternd process runs; (None, why) when it can't be read."""
    code, out, err = run("lantern", "status")
    if code != 0:
        if code is not None and "lanternd is not running" in err:
            try:
                if not lanternd_pids():
                    return None, NOT_RUNNING
            except Unknown as e:
                return None, f"lantern status: its socket doesn't answer, but {e}"
        return None, f"lantern status: {first(err, f'exit {code}')}"
    try:
        st = json.loads(out)
        phones = st.get("phones", [])  # lanternd leaves out an empty list
        return {p["serial"]: p for p in phones}, None
    except (ValueError, KeyError, TypeError, AttributeError) as e:
        return None, f"lantern status: unexpected output ({type(e).__name__})"


def lanternd_pids():
    """This user's `lantern daemon` processes (as the suite's --restore-permissions reads them:
    argv[0] named `lantern`, argv[1] `daemon`, real uid ours). A process that exits meanwhile is
    skipped; one that can't be read otherwise (or /proc itself) raises Unknown, so it never
    reads as "not running"."""
    uid, found = os.getuid(), []
    try:
        procs = list(PROC.iterdir())
    except OSError as e:
        raise Unknown(f"{PROC} can't be listed ({type(e).__name__})")
    for d in procs:
        if not d.name.isdigit():
            continue
        try:
            m = re.search(r"(?m)^Uid:\s+(\d+)", (d / "status").read_text(errors="replace"))
            if not m or int(m.group(1)) != uid:
                continue
            argv = [a.decode(errors="replace") for a in (d / "cmdline").read_bytes().split(b"\0")
                    if a]
        except (FileNotFoundError, ProcessLookupError):
            continue  # it exited meanwhile
        except OSError as e:
            raise Unknown(f"process {d.name} can't be read ({type(e).__name__})")
        if len(argv) >= 2 and Path(argv[0]).name == "lantern" and argv[1] == "daemon":
            found.append(int(d.name))
    return sorted(found)


def down():
    """("DOWN"|"UP"|"UNCLEAR", detail). DOWN: lanternd's socket under /run/user/<uid> doesn't
    answer and no lanternd process of this user runs (what --restore-permissions requires)."""
    code, _, err = run("lantern", "status")
    try:
        pids = lanternd_pids()
    except Unknown as e:
        return "UNCLEAR", str(e)
    detail = f"lanternd pids {', '.join(map(str, pids)) or 'none'}"
    if code is not None and code != 0 and "lanternd is not running" in err and not pids:
        return "DOWN", detail
    if code == 0 and pids:
        return "UP", detail
    return "UNCLEAR", f"{detail}; lantern status: {first(err, f'exit {code}')}"


def unit_now():
    """{"active", "enabled"} of lanternd.service, or Unknown."""
    _, active, err1 = run("systemctl", "--user", "is-active", "lanternd")
    _, enabled, err2 = run("systemctl", "--user", "is-enabled", "lanternd")
    a, e = active.strip(), enabled.strip()
    if a not in UNIT_STATES or e not in ENABLED_STATES:
        raise Unknown(f"systemctl --user is-active/is-enabled lanternd: {a or first(err1, '?')}"
                      f" / {e or first(err2, '?')}")
    return {"active": a, "enabled": e}


def records_dir():
    return home() / ".local/state/lantern/devices"


def flags(serial):
    """The device record's off/live/notif_access (False when absent), or None (no record)."""
    try:
        rec = json.loads((records_dir() / f"{serial}.json").read_text())
    except FileNotFoundError:
        return None
    except (OSError, ValueError) as e:
        raise Unknown(f"{serial}'s device record: {type(e).__name__}")
    return {k: bool(rec.get(k, False)) for k in ("off", "live", "notif_access")}


def attached():
    """The serials adb lists as `device`, or Unknown."""
    code, out, err = run("adb", "devices")
    if code != 0 or "List of devices" not in out:
        raise Unknown(f"adb devices: {first(err, f'exit {code}')}")
    return {p[0] for p in (l.split() for l in out.splitlines()[1:]) if len(p) == 2
            and p[1] == "device"}


def phone_session(serial):
    """(word, helper, journal, detail): word "RELEASED" (no helper process and no session
    journal on the phone), "NOT RELEASED" or "UNKNOWN"; whether a helper runs; whether the
    journal is there."""
    code, out, err = shell(serial, "pgrep -f 'dev[.]lantern[.]helper'; "
                                   f"ls {JOURNAL} 2>/dev/null; echo {END}")
    lines = [l.strip() for l in out.splitlines() if l.strip()]
    if code != 0 or not lines or lines[-1] != END:
        return "UNKNOWN", False, False, first(err, f"adb exit {code}")
    left = lines[:-1]
    helper, journal = any(l != JOURNAL for l in left), JOURNAL in left
    if left:
        return "NOT RELEASED", helper, journal, "left: " + " ".join(left)
    return "RELEASED", False, False, ""


def released(serial):
    """("RELEASED"|"NOT RELEASED"|"UNKNOWN", detail): no helper process and no session journal
    on the phone."""
    word, _, _, detail = phone_session(serial)
    return word, detail


def write_guard(serial):
    """Raises Refused unless no session is live on SERIAL: the phone has no helper and no
    journal, and lanternd is down or lists it in a state with no session due."""
    word, detail = released(serial)
    if word != "RELEASED":
        raise Refused(f"{serial} {word} {detail}".strip() + "; a session may be live there, so "
                      "nothing is written")
    phones, why = status()
    if phones is None and why != NOT_RUNNING:
        raise Refused(f"cannot tell whether lanternd serves {serial} ({why}); nothing written")
    state = (phones or {}).get(serial, {}).get("state", "not listed")
    if phones is not None and state in BUSY:
        raise Refused(f"lanternd lists {serial} {state}; nothing written")


def wait_until(secs, check):
    """Polls `check()` (returns (done, detail)) every POLL s for up to SECS s; (done, detail,
    seconds)."""
    t0 = time.monotonic()
    while True:
        done, detail = check()
        if done or time.monotonic() - t0 >= secs:
            return done, detail, time.monotonic() - t0
        time.sleep(POLL)


# ---- the backup directory ---------------------------------------------------------------------

def path(name):
    return DIR / name


def read_json(f):
    """A file of the backup directory, parsed; Unknown when it can't be read or parsed."""
    try:
        return json.loads(f.read_text())
    except FileNotFoundError:
        raise
    except (OSError, ValueError) as e:
        raise Unknown(f"{f.name} in {DIR} can't be read ({type(e).__name__}); don't edit it by "
                      "hand: show it to the controller")


def recorded(serial):
    try:
        d = read_json(path(f"{serial}.json"))
    except FileNotFoundError:
        raise Refused(f"{serial} was not recorded: run `record {serial}` (step 1) first")
    if not isinstance(d, dict) or "choice" not in d:
        raise Unknown(f"{serial}.json in {DIR} is not a step 1 record")
    return d


def recorded_values(serial):
    """Step 1's record of SERIAL with its phone values; Refused for a phone that stayed
    unplugged (Lantern never touched it: its restore is a no-op)."""
    d = recorded(serial)
    if "settings" not in d:
        raise Refused(f"{serial} has no phone values from step 1 (it stayed unplugged): nothing "
                      "to compare or put back; its restore is a no-op")
    return d


def recorded_phones():
    out = []
    for f in sorted(DIR.glob("*.json")):
        d = read_json(f)
        if isinstance(d, dict) and "choice" in d:
            out.append(d)
    return out


def t0():
    try:
        return path("t0.txt").read_text().strip()
    except FileNotFoundError:
        raise Refused("no start time: run `record-pc` (step 1) first")


def unit_recorded():
    try:
        was = read_json(path("unit.txt"))
    except FileNotFoundError:
        raise Refused("no unit record: run `record-pc` (step 1) first")
    if not isinstance(was, dict) or not {"active", "enabled"} <= set(was):
        raise Unknown(f"unit.txt in {DIR} is not a step 1 record")
    return was


# ---- step 1 -----------------------------------------------------------------------------------

def suite_state_line():
    p = home() / SUITE_STATE
    if not p.exists():
        return "NO SUITE STATE FILE"
    try:
        posts = json.loads(p.read_text()).get("post_notifications", {})
        entries = ", ".join(f"{s}: {'granted' if g else 'not granted'} before"
                            for s, g in posts.items())
    except (ValueError, AttributeError, OSError) as e:
        entries = f"unreadable ({type(e).__name__})"
    return f"SUITE STATE FILE PRESENT (kept for --restore-permissions): {entries or 'no entries'}"


def lantern_vars():
    code, out, err = run("systemctl", "--user", "show-environment")
    if code != 0:
        raise Unknown(f"systemctl --user show-environment: {first(err, f'exit {code}')}")
    return [l for l in out.splitlines() if l.startswith("LANTERN_")]


def cmd_record_pc(a):
    """Step 1 (PC): the start time, the backup of his PC files, the unit's state. Never
    overwrites: refuses when any of them exists."""
    have = [n for n in ("t0.txt", "before.tgz", "unit.txt") if path(n).exists()]
    if have:
        try:
            started = path("t0.txt").read_text().strip() or "unknown (t0.txt is empty)"
        except OSError:
            started = "unknown (no t0.txt)"
        print(f"REFUSED: step 1 was recorded already ({', '.join(have)} in {DIR}, started "
              f"{started}); nothing overwritten")
        print("  If this is this session's first record-pc, that backup is from an earlier "
              "attempt and its targets are that attempt's: show this to the controller, and "
              "move the directory aside only with Sahaj's OK.")
        return 2
    unit = unit_now()
    found = lantern_vars()
    stamp = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
    absent, part, made = [], path("before.tgz.part"), []
    try:
        DIR.mkdir(parents=True, exist_ok=True)
        os.chmod(DIR, 0o700)
        with tarfile.open(part, "w:gz") as tar:
            for rel in BACKUP:
                if (home() / rel).exists():
                    tar.add(home() / rel, arcname=rel)
                else:
                    absent.append(rel)
        os.replace(part, path("before.tgz"))
        made.append(path("before.tgz"))
        for name, text in (("unit.txt", json.dumps(unit) + "\n"), ("t0.txt", stamp + "\n")):
            made.append(path(name))
            path(name).write_text(text)
    except (OSError, tarfile.TarError) as e:
        for f in (part, *made):
            f.unlink(missing_ok=True)
        where = getattr(e, "filename", None)
        raise Unknown(f"the PC backup could not be written ({type(e).__name__}"
                      + (f" on {where}" if where else "") + "); nothing kept: fix that, then run "
                      "record-pc again")
    print(f"RECORDED: start time {stamp}; lanternd {unit['active']}, Start at login "
          f"{unit['enabled']}; PC files backed up in {path('before.tgz')}"
          + "".join(f"\n  absent: ~/{r}" for r in absent))
    print(suite_state_line())
    if found:
        print("SET: " + " ".join(found) + " (a leftover of an earlier run: ask before going on)")
        return 1
    print("NO LANTERN_ VARIABLES")
    return 0


def choice_of(serial, devs, phones, rec):
    state = (phones or {}).get(serial, {}).get("state")
    if serial not in devs:
        return "unplugged", state
    if state in LIVE or rec["live"]:
        return "live", state
    if rec["off"]:
        return "off", state
    return "waiting", state


def journal_origs(serial):
    """{key: orig} from the phone's session journal ("null" for an absent key); None when it
    can't be read or parsed."""
    try:
        text = shell_read(serial, f"cat {JOURNAL}", "the session journal")
        j = json.loads(text)
    except (Unknown, ValueError):
        return None
    entries = j.get("entries") if isinstance(j, dict) and "entries" in j else [j]
    origs = {}
    for e in entries if isinstance(entries, list) else []:
        if isinstance(e, dict) and "key" in e:
            origs[e["key"]] = "null" if e.get("orig") is None else str(e["orig"])
    return origs


def post(serial):
    """POST_NOTIFICATIONS of user 0 for the companion: "granted", "not granted" or "absent"."""
    out = shell_read(serial, f"dumpsys package {COMPANION}", "dumpsys package")
    if f"Package [{COMPANION}]" not in out:
        return "absent"
    user = None
    for line in out.splitlines():
        m = re.match(r"\s*User (\d+):", line)
        if m:
            user = int(m.group(1))
        elif user == 0 and "android.permission.POST_NOTIFICATIONS" in line:
            return "granted" if "granted=true" in line else "not granted"
    return "not granted"


def listeners(serial):
    return shell_read(serial, "settings --user 0 get secure enabled_notification_listeners",
                      "the listener list")


def others(text):
    """The listener list without Lantern's entry, in order; empty and `null` are the same."""
    text = text.strip()
    return [] if text in ("", "null") else [e for e in text.split(":") if e and e not in LISTENERS]


def step1_view(serial, phones, why):
    """What step 1 may read on SERIAL: {state, helper, journal} when lanternd and the phone
    agree, else the reason (a string) why nothing may be recorded now. Agreeing: lanternd lists
    it `ready` and the phone has a helper and its journal (his values are the journal's
    originals); or lanternd has no session due there (waiting, off, not listed, not running) and
    no helper runs (a journal alone is a dead session's: his values are its originals). Every
    other combination is a session starting, ending or retrying: the live values may turn into
    Lantern's while they are read."""
    if phones is None and why != NOT_RUNNING:
        raise Unknown(why)
    state = (phones or {}).get(serial, {}).get("state") or (
        "lanternd not running" if phones is None else "not listed")
    word, helper, journal, detail = phone_session(serial)
    if word == "UNKNOWN":
        raise Unknown(f"{serial}: {detail}")
    if state == "ready" and not (helper and journal):
        return f"lanternd lists it ready but the phone has {detail or 'no helper and no journal'}"
    if state in BUSY and state != "ready":
        return f"lanternd lists it {state} (a session is due there)"
    if state != "ready" and helper:
        return f"lanternd lists it {state} but a helper runs there ({detail})"
    return {"state": state, "helper": helper, "journal": journal}


def cmd_record(a):
    """Step 1 (phone): his on/off choice, his three settings (the restore targets), the
    leftover, the listener list and POST_NOTIFICATIONS. Never overwrites. Records only while
    lanternd and the phone agree on the session (`step1_view`), checked before and again after
    the reads; otherwise NOT RELEASED and nothing is stored."""
    serial = a.serial
    p = path(f"{serial}.json")
    old = recorded(serial) if p.exists() else None
    if old is not None and "settings" in old:
        print(f"REFUSED: {serial} was recorded at step 1 ({p}); not overwritten")
        show(serial)
        return 2
    if not path("t0.txt").exists():
        raise Refused("run `record-pc` (step 1) first")
    devs = attached()
    phones, why = status()
    if phones is None and why != NOT_RUNNING:
        raise Unknown(why)
    listed = (phones or {}).get(serial, {}).get("state")
    if serial not in devs and listed in BUSY:
        raise Unknown(f"{serial} is not on adb but lanternd lists it {listed} (inside the "
                      "unplug grace, or a session start): run this again in 15 s")
    if old is not None:
        # Unplugged at step 1: its choice and flags stay as found; its phone values are added
        # once he has plugged it in.
        data = old
        if serial not in devs:
            print(f"NOT ATTACHED: {serial} is still not plugged in; plug it in, then run this "
                  "again")
            show(serial)
            return 1
    else:
        rec = flags(serial) or {"off": False, "live": False, "notif_access": False}
        choice, state = choice_of(serial, devs, phones, rec)
        data = {"serial": serial, "choice": choice,
                "state": state or ("lanternd not running" if phones is None else "not listed"),
                "flags": rec}
    if serial in devs:
        before = step1_view(serial, phones, why)
        if isinstance(before, str):
            print(f"NOT RELEASED: {serial}: {before}; nothing recorded. Run this again once "
                  "lanternd has settled (`phones`), in a few seconds")
            return 2
        values = read3(serial)
        source, origs = "live values (no session)", None
        if before["journal"]:
            origs = journal_origs(serial)
            if origs is None:
                raise Unknown(f"{serial}: its session journal can't be read yet; nothing "
                              "recorded, run this again in a few seconds")
            values.update({k: v for k, v in origs.items() if k in values})
            source = ("the session journal's originals" if before["helper"] else
                      "the originals in the journal a dead session left")
        imes, leftover = clean(values[ENABLED_IMES[1]])
        values[ENABLED_IMES[1]] = imes
        if values[DEFAULT_IME[1]] == IME:
            leftover = True
            values[DEFAULT_IME[1]] = (imes.split(":")[0].split(";")[0]
                                      if imes not in ("", "null") else "null")
        data.update(settings=values, source=source, leftover=leftover,
                    listeners=listeners(serial), post=post(serial))
        # the same view again after the reads, or they may be Lantern's values
        after = step1_view(serial, *status())
        if after != before or (before["journal"] and journal_origs(serial) != origs):
            now = after if isinstance(after, str) else f"lanternd lists it {after['state']}"
            print(f"NOT RELEASED: {serial} changed while step 1 read it (before: lanternd "
                  f"listed it {before['state']}; now: {now}); what was read is discarded, "
                  "nothing recorded. Run this again once lanternd has settled (`phones`)")
            return 2
    DIR.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(data, indent=1) + "\n")
    print(f"RECORDED: {p}")
    show(serial)
    return 0


def show(serial):
    d = recorded(serial)
    print(f"{serial}: choice={d['choice']} (state {d['state']}, flags "
          + " ".join(f"{k}={v}" for k, v in d["flags"].items()) + ")")
    if "settings" in d:
        # never the values (keyboard ids name his apps): they are in the record file
        st = d["settings"]
        for ns, key in KEYS:
            v = st[key]
            what = ("absent" if v == "null" else
                    f"{len([e for e in v.split(':') if e])} entries" if key == ENABLED_IMES[1]
                    else "recorded")
            print(f"  {ns} {key}: {what}")
        print(f"  source: {d['source']}; leftover Lantern keyboard: "
              f"{'yes' if d['leftover'] else 'no'}; the values are in {path(serial + '.json')}")
        listed = any(e in LISTENERS for e in d["listeners"].split(":"))
        print(f"  listeners: {len(others(d['listeners']))} other entries, companion "
              f"{'listed' if listed else 'not listed'}; POST_NOTIFICATIONS: {d['post']}")
    else:
        print("  unplugged at step 1: no phone values recorded yet")


def cmd_show(a):
    show(a.serial)
    return 0


# ---- read-only checks -------------------------------------------------------------------------

def cmd_phones(a):
    phones, why = status()
    if phones is None:
        print(f"LANTERND NOT ANSWERING: {why}")
        return 1
    if not phones:
        print("NO PHONES LISTED")
    for s, p in phones.items():
        n = p.get("notifications") or {}
        notif = n.get("state", "-") + (f" ({n['msg']})" if n.get("msg") else "")
        print(s, p.get("state"), "off" if p.get("off") else "-", "notifications", notif)
    return 0


def cmd_flags(a):
    d = records_dir()
    files = sorted(d.glob("*.json")) if d.is_dir() else []
    if not files:
        print("NO RECORDS")
    for f in files:
        # Plan 7's two keys too (the record says only whether the option is on and whether a
        # delete is owed, never whether an item exists or what it holds). One read per record.
        try:
            rec = json.loads(f.read_text())
        except (OSError, ValueError) as e:
            raise Unknown(f"{f.stem}'s device record: {type(e).__name__}")
        if not isinstance(rec, dict):
            raise Unknown(f"{f.stem}'s device record: not an object")
        keys = ("off", "live", "notif_access", "remember_pin", "pin_rejected")
        print(f.stem, " ".join(f"{k}={bool(rec.get(k, False))}" for k in keys))
    return 0


def cmd_env(a):
    found = lantern_vars()
    print("SET: " + " ".join(found) if found else "NO LANTERN_ VARIABLES")
    return 1 if found else 0


def cmd_attached(a):
    devs = attached()
    print(f"{a.serial} {'ATTACHED' if a.serial in devs else 'NOT ATTACHED'}")
    return 0 if a.serial in devs else 1


def cmd_released(a):
    rc = 0
    for s in a.serials:
        word, detail = released(s)
        print(s, word, detail)
        rc = max(rc, 0 if word == "RELEASED" else 2 if word == "UNKNOWN" else 1)
    return rc


def cmd_wait_released(a):
    done, rel, secs = wait_until(a.secs, lambda: (lambda r: (
        all(w == "RELEASED" for w, _ in r.values()), r))({s: released(s) for s in a.serials}))
    if done:
        print(f"RELEASED after {secs:.0f} s: {' '.join(a.serials)}")
        return 0
    print(f"NOT RELEASED after {a.secs:.0f} s: " + "; ".join(
        f"{s} {w} {d}".strip() for s, (w, d) in rel.items()))
    return 1


def cmd_down(a):
    word, detail = down()
    print(word, detail)
    return 0 if word == "DOWN" else 1


def cmd_wait_down(a):
    def check():
        word, detail = down()
        rel = {s: released(s) for s in a.serials}
        return word == "DOWN" and all(w == "RELEASED" for w, _ in rel.values()), (word, detail,
                                                                                  rel)
    done, (word, detail, rel), secs = wait_until(a.secs, check)
    if done:
        print(f"DOWN AND RELEASED after {secs:.0f} s ({detail}; " + ", ".join(rel) + " released)")
        return 0
    print(f"NOT DOWN AND RELEASED after {a.secs:.0f} s: lanternd {word} ({detail}); " + "; ".join(
        f"{s} {w} {d}".strip() for s, (w, d) in rel.items()))
    return 1


def settle(serial, want, secs):
    def check():
        phones, why = status()
        last = why if phones is None else (phones.get(serial) or {}).get("state", "not listed")
        return last == want, last
    done, last, took = wait_until(secs, check)
    if done:
        print(f"SETTLED: {serial} {want} after {took:.0f} s")
        return True
    print(f"NOT SETTLED after {secs:.0f} s: {serial} reads {last}, wanted {want}")
    return False


def cmd_settle(a):
    return 0 if settle(a.serial, a.state, a.secs) else 1


def cmd_zen(a):
    v = read_setting(a.serial, "global", "zen_mode")
    if v == "0":
        print(f"{a.serial} DND OFF")
        return 0
    print(f"{a.serial} DND ON (zen_mode {v})" if v.isdigit() else
          f"{a.serial} DND UNKNOWN (zen_mode {v})")
    return 1 if v.isdigit() else 2


def same3(serial):
    """(True/False, lines): his three settings now against step 1. Raises Refused while a
    session is live (the live values are then Lantern's)."""
    his = recorded_values(serial)["settings"]
    word, detail = released(serial)
    if word != "RELEASED":
        raise Refused(f"NOT COMPARED: {serial} {word} {detail}".strip() + " (with a session live "
                      "the values are Lantern's)")
    now = read3(serial)
    diff = [k for _, k in KEYS if his[k] != now[k]]
    return not diff, [f"  {k}: differs (his value is in {path(serial + '.json')})"
                      for k in diff]


def cmd_same3(a):
    ok, lines = same3(a.serial)
    print(f"SAME: {a.serial}'s three settings are his values from step 1" if ok else
          f"DIFFERENT: {a.serial}\n" + "\n".join(lines))
    return 0 if ok else 1


def cmd_heal_check(a):
    """3a: the live session's journal records his keyboards, never Lantern's, as the originals."""
    origs = journal_origs(a.serial)
    if origs is None or ENABLED_IMES[1] not in origs or DEFAULT_IME[1] not in origs:
        print(f"UNKNOWN: {a.serial}: no readable session journal with both keyboard entries "
              "(is the phone connected?)")
        return 2
    bad = [k for k in (ENABLED_IMES[1], DEFAULT_IME[1]) if holds_lantern(k, origs[k])]
    print(f"HEALED: {a.serial}'s journal originals hold no Lantern keyboard" if not bad else
          f"NOT HEALED: {a.serial}'s journal original of {', '.join(bad)} holds the Lantern "
          "keyboard")
    return 1 if bad else 0


def cmd_listeners(a):
    before, now = recorded_values(a.serial)["listeners"], listeners(a.serial)
    listed = any(e in LISTENERS for e in now.split(":"))
    if others(before) != others(now):
        path(f"listeners-{a.serial}-now.txt").write_text(now + "\n")
        print(f"DIFFERENT: {a.serial}: other apps' entries changed ({len(others(before))} at "
              f"step 1, {len(others(now))} now); the list read now is in "
              f"listeners-{a.serial}-now.txt for a comparison by hand, never in a commit")
        return 1
    print(f"SAME {'PLUS' if listed else 'WITHOUT'} COMPANION: {a.serial}'s other entries are "
          "as at step 1, in order")
    return 0 if listed or not a.want_companion else 1


def cmd_post(a):
    before, now = recorded_values(a.serial)["post"], post(a.serial)
    if before == now or (before == "absent" and now == "not granted"):
        print(f"SAME: {a.serial} POST_NOTIFICATIONS {now} (step 1: {before})")
        return 0
    print(f"DIFFERENT: {a.serial} POST_NOTIFICATIONS {now}, step 1: {before}")
    return 1


def cmd_pid(a):
    code, out, err = shell(a.serial, f"pidof {COMPANION}; echo {END}")
    lines = [l.strip() for l in out.splitlines() if l.strip()]
    if code != 0 or not lines or lines[-1] != END:
        raise Unknown(f"{a.serial}: pidof: {first(err, f'adb exit {code}')}")
    pids = lines[:-1]
    print(f"{a.serial} COMPANION RUNNING pid {' '.join(pids)}" if pids else
          f"{a.serial} COMPANION NOT RUNNING")
    return 0


def cmd_unit(a):
    was = unit_recorded()
    now = unit_now()
    words = {k: "SAME" if was[k] == now[k] else "DIFFERENT" for k in ("active", "enabled")}
    print(f"{words['active']}: lanternd {now['active']} (step 1 {was['active']})")
    print(f"{words['enabled']}: Start at login {now['enabled']} (step 1 {was['enabled']})")
    return 0 if was == now else 1


def cmd_toml(a):
    try:
        with tarfile.open(path("before.tgz")) as tar:
            try:
                with tar.extractfile(TOML) as f:
                    old = f.read().decode()
            except KeyError:
                old = None
    except FileNotFoundError:
        raise Refused("no backup: run `record-pc` (step 1) first")
    except (OSError, tarfile.TarError, UnicodeDecodeError) as e:
        raise Unknown(f"the PC backup {path('before.tgz')} can't be read ({type(e).__name__}); "
                      "nothing touched: show it to the controller")
    p = home() / TOML
    now = p.read_text() if p.exists() else None
    if old == now:
        print("SAME" + (": settings.toml absent before and now" if now is None else
                        ": settings.toml as at step 1"))
        return 0
    why = ("absent in the backup" if old is None else "absent now" if now is None else
           "content differs")
    if not a.put_back:
        print(f"DIFFERENT: settings.toml {why}")
        return 1
    if old is None:
        p.unlink()
    else:
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(old)
    now = p.read_text() if p.exists() else None
    print(f"{'OK' if now == old else 'MISMATCH'}: settings.toml put back ({why} before)")
    return 0 if now == old else 1


def cmd_pins(a):
    """Step 5: how many entries of a serial are pinned (counts only, never names)."""
    tag = f"p{a.serial}"
    applets = home() / ".config/plasma-org.kde.plasma.desktop-appletsrc"
    panel = applets.read_text(errors="replace").count(tag) if applets.exists() else 0
    try:
        import sqlite3
        db = home() / ".local/share/kactivitymanagerd/resources/database"
        if not db.exists():
            raise FileNotFoundError(db)
        c = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
        try:
            fav = c.execute("select count(*) from ResourceLink where targettedResource like ?",
                            (f"%{tag}%",)).fetchone()[0]
        finally:
            c.close()
    except Exception as e:  # noqa: BLE001 - any failure means "ask him"
        print(f"FAVOURITES UNREADABLE ({type(e).__name__}); panel {panel}: ask him to look")
        return 2
    print("NOTHING PINNED" if panel == fav == 0 else "PINNED", f"(panel {panel}, favourites {fav})")
    return 0 if panel == fav == 0 else 1


def journal_lines(since):
    code, out, err = run("journalctl", "--user", "-u", "lanternd", "--since", since,
                         "--no-pager", "-o", "short-iso", timeout=60)
    if code != 0:
        raise Unknown(f"journalctl: {first(err, f'exit {code}')}")
    return [ANSI.sub("", l) for l in out.splitlines()]


def field(line, name):
    m = re.search(rf"\b{name}=\"?([^\"\s]*)\"?", line)
    return m.group(1) if m else "?"


ACCESS = ("notification access granted", "notification access already granted",
          "notification access removed", "notification access gone",
          "notification access not read back", "notification access not confirmed",
          "notification access not removed", "notification access step timed out")


FIELDS = re.compile(r"\b(pkg|package|app|user|title|text)=(\"[^\"]*\"|\S+)")
DOTTED = re.compile(r"\b[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)+\b")


def masked(message):
    """A lanternd log message with every package-like name (other than Lantern's own) and
    every app, user, title or text field masked."""
    message = FIELDS.sub(lambda m: f"{m.group(1)}=…", message)
    return DOTTED.sub(lambda m: m.group(0) if m.group(0).startswith("dev.lantern")
                      else "<name>", message)


def cmd_journal(a):
    """lanternd's journal since step 1 (or a mark), reduced to what the step needs. Never a
    whole line: no package of another app, no title, no text."""
    if not a.since_mark:
        since = t0()
    else:
        try:
            since = path(f"mark-{a.since_mark}.txt").read_text().strip()
        except FileNotFoundError:
            raise Refused(f"no mark {a.since_mark!r}: run `mark {a.since_mark}` first")
    hits = []
    if a.kind == "pin":  # JSON, the daemon's own entries only (see pin_report)
        command = daemon_command()
        known = known_serials()
        hits, flight = pin_report(journal_json(since), known, command)
        if not hits and not flight:
            print(f"NO PIN LINE since {since}")
            return 1
        print(f"FOUND {len(hits)} pin line(s) since {since}:")
        for h in hits + flight:
            print(f"  {h}")
        return 0
    lines = journal_lines(since)
    for line in lines:
        when = line.split(" ", 1)[0]
        if a.kind == "access":
            phrase = next((p for p in ACCESS if p in line), None)
            if phrase:
                hits.append(f"{when} {field(line, 'serial')} {phrase}")
        elif a.kind == "click" and "phone notification clicked" in line:
            pkg = field(line, "pkg")
            hits.append(f"{when} {field(line, 'serial')} token={field(line, 'token')} "
                        f"pkg={'the companion' if pkg == COMPANION else 'another app'}")
        elif a.kind == "user10" and "phone notification shown" in line \
                and re.search(r"\buser=10(\s|$)", line):
            hits.append(when)  # that it appeared and its time, nothing else
        elif a.kind == "errors":
            m = re.search(r"\b(ERROR|WARN)\b\s*(.*)", line)
            if m:
                hits.append(f"{when} {m.group(1)} {masked(m.group(2))}")
    if not hits:
        print(f"NO {a.kind.upper()} LINE since {since}")
        return 1
    print(f"FOUND {len(hits)} {a.kind} line(s) since {since}:")
    for h in hits:
        print(f"  {h}")
    return 0


# Plan 7: lanternd's saved-PIN journal lines, as the code at the Plan 7 head logs them. `journal
# pin` is a strict allow-list: a line is printed only when its message starts with one of these
# phrases (longest first), with only the fields below, each value checked against what the code
# can log, and a serial only when a device record names it. It never prints anything else of a
# line (no package, title, text or other field).
PIN_LINES = ("lanternd is stopping during a saved-PIN attempt; it is forgotten next time",
             "saved PIN forgotten; pin_rejected not cleared",
             "remember PIN refused: undo-setup is running on it",
             "saved PIN: rejected by the phone; forgetting it",
             "saved PIN: unlock not confirmed; forgetting it",
             "saved PIN: a new session before its result",
             "remember PIN refused: unknown phone",
             "saved PIN: no unlock result in time", "saved PIN: handed to the session",
             "saved PIN: unlocked the phone", "saved PIN: not typed, kept",
             "saved PIN: pin_rejected not written", "saved PIN: pin_rejected not cleared",
             "saved PIN: not stored (option off)", "saved PIN: the lookup task failed",
             "saved PIN: forget failed", "saved PIN: not stored", "saved PIN: not used",
             "saved PIN: forgotten", "saved PIN: stored", "unlock result for no attempt",
             "remember PIN switched in Lantern", "remember PIN refused", "unlock result",
             "PIN handed to the session")
# How each way an automatic attempt can end is logged (with the attempt's serial).
PIN_ENDINGS = ("unlock result", "saved PIN: no unlock result in time", "saved PIN: not used",
               "saved PIN: a new session before its result",
               "lanternd is stopping during a saved-PIN attempt; it is forgotten next time",
               "saved PIN: unlocked the phone", "saved PIN: not typed, kept",
               "saved PIN: rejected by the phone; forgetting it",
               "saved PIN: unlock not confirmed; forgetting it")
PIN_REASONS = {"already unlocked", "wrong PIN", "unlock not confirmed", "lock screen not reached",
               "lock state unknown", "busy", "unlock failed"}
PIN_WHYS = {"stretch ended", "option off", "rejected", "no saved PIN", "record not written",
            "busy", "not sent", "no secret service", "wallet locked",
            "a wallet prompt is needed", "timed out", "wireless connection", "generic serial"}
PIN_VALUES = {
    "ok": lambda v: v in ("true", "false"),
    "on": lambda v: v in ("true", "false"),
    "count": lambda v: re.fullmatch(r"\d{1,3}", v) is not None,
    "reason": lambda v: v in PIN_REASONS,
    "why": lambda v: v in PIN_WHYS or re.fullmatch(
        r"\d{1,3} items|bus error (io|no default collection|[A-Za-z_]\w*(\.[A-Za-z_]\w*)+)",
        v) is not None,
}
PIN_FIELDS = tuple(PIN_VALUES)
# `<time> <host> lantern[<pid>]: [<tracing time>] <LEVEL> [lantern::<target>:] <message>`
# Only lanternd's own journal entries count. `journal pin` reads the unit's journal as JSON and
# takes an entry only when its process is the daemon: its recorded command line is the one the
# unit file in this repository starts (`ExecStart=…/lantern daemon`), compared, never printed.
# The windows lanternd opens (`lantern open …`) log into the same unit under their own pid, on
# some paths from `lantern::daemon::…`: they are never read. Its message must also come from a
# module that runs in lanternd.
LANTERND_TARGETS = ("daemon", "unlock", "secrets", "undo", "tray", "notices", "notifs",
                    "connect")
PIN_MESSAGE = re.compile(
    r"^\s*(?:\S*\d\S*\s+)?(?:TRACE|DEBUG|INFO|WARN|ERROR)\s+lantern::(?:"
    + "|".join(LANTERND_TARGETS) + r")(?:::\w+)*:\s+(?P<msg>.*)$")
# systemd's own lines for the unit: a lanternd start or stop ends every attempt of the old one
UNIT_MESSAGE = re.compile(r"^(?:(?P<what>Started|Stopped) lanternd\b|lanternd\.service: "
                          r"(?P<exit>Main process exited))")
UNIT_FILE = REPO / "host/lantern/packaging/lanternd.service"
HANDED = ("saved PIN: handed to the session",)
# A field's value: quoted, or (a `%` Display value such as `why=a wallet prompt is needed`) up
# to the next ` key=` or the end of the line.
PIN_FIELD = re.compile(r'\b(\w+)=("(?:[^"\\]|\\.)*"|.*?)(?=\s+\w+=|\s*$)')


def daemon_command():
    """(program name, arguments) of the daemon as the unit file in the repository starts it."""
    try:
        text = UNIT_FILE.read_text()
    except OSError as e:
        raise Refused(f"the unit file {UNIT_FILE.name} can't be read ({type(e).__name__}); "
                      "no verdict")
    m = re.search(r"(?m)^ExecStart=(\S+)(.*)$", text)
    if not m:
        raise Refused(f"no ExecStart in {UNIT_FILE.name}; no verdict")
    return os.path.basename(m[1]), m[2].split()


def journal_json(since):
    """The unit's journal since `since` as JSON entries; a refusal when it can't be read so."""
    code, out, err = run("journalctl", "--user", "-u", "lanternd", "--since", since,
                         "--no-pager", "-o", "json", timeout=60)
    if code != 0:
        raise Unknown(f"journalctl: {first(err, f'exit {code}')}")
    entries = []
    for line in out.splitlines():
        if not line.strip():
            continue
        try:
            e = json.loads(line)
        except ValueError:
            e = None
        if not isinstance(e, dict):
            raise Refused("lanternd's journal can't be read as JSON entries; no verdict")
        entries.append(e)
    return entries


def entry_text(e, key):
    v = e.get(key)
    if isinstance(v, list):  # journald's form for a value that isn't valid UTF-8
        try:
            return bytes(v).decode("utf-8", "replace")
        except (TypeError, ValueError):
            return None
    return v if isinstance(v, str) else None


def entry_when(e):
    try:
        us = int(e.get("__REALTIME_TIMESTAMP"))
    except (TypeError, ValueError):
        return "?"
    return datetime.fromtimestamp(us / 1e6).astimezone().strftime("%Y-%m-%dT%H:%M:%S%z")


def is_daemon(e, command):
    """True: the daemon's entry; False: another process's; None: no command line recorded."""
    cmdline = entry_text(e, "_CMDLINE")
    if cmdline is None:
        return None
    parts = cmdline.split()
    return bool(parts) and os.path.basename(parts[0]) == command[0] and parts[1:] == command[1]


def pin_line(msg, when, known):
    """(time, serial as logged or None, serial to print, phrase, fields) of one of lanternd's
    saved-PIN messages, else None. `known`: the serials the device records name."""
    m = PIN_MESSAGE.match(ANSI.sub("", msg))
    if not m:
        return None
    msg = m["msg"]
    phrase = next((p for p in PIN_LINES
                   if msg == p or msg.startswith(p + " ")), None)
    if phrase is None:
        return None
    found = {k: v[1:-1] if v.startswith('"') else v
             for k, v in PIN_FIELD.findall(msg[len(phrase):])}
    serial = found.get("serial") or None
    fields = [f"{k}={found[k] if PIN_VALUES[k](found[k]) else '?'}"
              for k in PIN_FIELDS if k in found and found[k] != ""]
    return when, serial, serial if serial in known else "?", phrase, fields


def pin_report(entries, known, command):
    """`journal pin`'s lines, then for every phone they name whether an automatic attempt is in
    flight: its last `saved PIN: handed to the session` has no ending after it (its `unlock
    result`, the expiry, `not used`, a new session, lanternd stopping or starting: systemd's
    line for the unit, or a new invocation id between two of lanternd's own entries).
    Only the daemon's entries are read. An attempt it can't place (a line of it that names no
    phone, or a hand-off line whose process wasn't recorded) is UNKNOWN; when neither a start
    nor an ending is seen, an attempt stays in flight."""
    hits, flight, before, shown = [], {}, {}, {}
    invocation = None
    for e in entries:
        msg = entry_text(e, "MESSAGE") or ""
        when = entry_when(e)
        if entry_text(e, "_COMM") == "systemd":
            u = UNIT_MESSAGE.match(msg)
            if u:
                hits.append(f"{when} lanternd "
                            f"{'stopped' if u['exit'] else u['what'].lower()}")
                for s in flight:
                    flight[s] = False
            continue
        own = is_daemon(e, command)
        if own is None:  # the unit's, but its process is unknown: never read, except that a
            got = pin_line(msg, when, known)  # hand-off it may carry makes the verdict UNKNOWN
            if got is not None and got[3] in HANDED:
                hits.append(" ".join([when, got[2], got[3], "(process not recorded)"]))
                if got[1] is not None:
                    shown[got[1]] = got[2]
                flight[got[1]] = "unknown"
            continue
        if not own:
            continue
        inv = entry_text(e, "_SYSTEMD_INVOCATION_ID") or None  # empty: as missing
        if invocation is not None and inv is not None and inv != invocation:
            hits.append(f"{when} lanternd started (new invocation)")
            for s in flight:
                flight[s] = False
        if inv is not None:
            invocation = inv
        got = pin_line(msg, when, known)
        if got is None:
            continue
        when, serial, show, phrase, fields = got
        hits.append(" ".join([when, show, phrase, *fields]))
        if serial is None:
            if phrase in HANDED:
                flight[None] = "unknown"
            elif phrase in PIN_ENDINGS or phrase == "unlock result for no attempt":
                for s, f in flight.items():
                    if f is True:
                        flight[s] = "unknown"
            continue
        shown[serial] = show
        if phrase in HANDED:
            flight[serial] = True
        elif phrase == "unlock result":
            before[serial] = flight.get(serial, False)
            flight[serial] = False
        elif phrase == "unlock result for no attempt":
            # that result answered no attempt: one in flight before it still is
            # (and one handed on after that result stays in flight)
            flight[serial] = before.pop(serial, False) or flight.get(serial) is True
        elif phrase in PIN_ENDINGS:
            flight[serial] = False
        else:
            flight.setdefault(serial, False)
    words = {True: "ATTEMPT IN FLIGHT", False: "NO ATTEMPT IN FLIGHT",
             "unknown": "UNKNOWN (an attempt the journal can't place: wait 60 s and read again)"}
    out = [f"{shown.get(s, '?')}: {words[f]}" for s, f in flight.items() if s is not None]
    if flight.get(None) == "unknown":
        out.append(f"?: {words['unknown']}")
    # every phone the records name gets a verdict: one with no PIN line since the mark had no
    # hand-off since it (the sheet writes each mark when none can be in flight)
    # (unless an attempt the journal can't place may be theirs)
    none = words["unknown"] if flight.get(None) == "unknown" else "NO HAND-OFF SINCE THE MARK"
    out += [f"{s}: {none}" for s in sorted(known) if s not in flight]
    return hits, sorted(out)


def known_serials():
    """The serials the device records name (what `flags` lists)."""
    d = records_dir()
    return {f.stem for f in d.glob("*.json")} if d.is_dir() else set()


# Plan 7: the desktop's Secret Service (KDE Wallet). Only three read-only calls ever reach it,
# each with `--auto-start=no` (never activating the service): `ReadAlias("default")` (the
# collection lanternd uses), that collection's `Locked` property, and `SearchItems`, which
# answers item paths. Never a secret (`GetSecret`), never `Unlock`, never a monitor.
WALLET = "org.freedesktop.secrets"
WALLET_SERVICE_PATH = "/org/freedesktop/secrets"
WALLET_SERVICE = "org.freedesktop.Secret.Service"
BUSCTL = ("busctl", "--user", "--auto-start=no", "--json=short")
NO_SERVICE = ("not provided by any", "NameHasNoOwner", "ServiceUnknown", "has no owner",
              "not activatable", "does not exist")
SERIAL_WORD = re.compile(r"[A-Za-z0-9][A-Za-z0-9._:-]*")
OBJECT_PATH = re.compile(r"/[A-Za-z0-9_]+(/[A-Za-z0-9_]+)*")


class WalletUnknown(Exception):
    """The wallet can't be read; the text is a fixed phrase."""


def json_doc(out):
    try:
        return json.loads(out)
    except (TypeError, ValueError):
        return None


def wallet_call(*argv, want):
    """One busctl call; its JSON `data` when its type is `want`, else WalletUnknown with a
    fixed reason (no service text is ever printed)."""
    code, out, err = run(*BUSCTL, *argv, timeout=10)
    if code != 0:
        raise WalletUnknown("no secret service" if any(n in err for n in NO_SERVICE)
                            else "the Secret Service answered with an error")
    doc = json_doc(out)
    if not isinstance(doc, dict) or doc.get("type") != want:
        raise WalletUnknown("an answer this tool can't read")
    return doc.get("data")


def wallet_locked():
    """The default collection's `Locked` (resolved through `ReadAlias("default")`, as lanternd
    does): True/False; WalletUnknown when there is none or it can't be read."""
    path = wallet_call("call", WALLET, WALLET_SERVICE_PATH, WALLET_SERVICE, "ReadAlias", "s",
                       "default", want="o")
    # busctl's JSON for a method call carries its out-arguments as a list (a one-element list of the path).
    if isinstance(path, list) and len(path) == 1:
        path = path[0]
    if path == "/":
        raise WalletUnknown("no default wallet")
    if not isinstance(path, str) or not OBJECT_PATH.fullmatch(path):
        raise WalletUnknown("an answer this tool can't read")
    locked = wallet_call("get-property", WALLET, path, "org.freedesktop.Secret.Collection",
                         "Locked", want="b")
    if not isinstance(locked, bool):
        raise WalletUnknown("an answer this tool can't read")
    return locked


def saved_count(serial):
    """How many items carry Lantern's attributes for `serial` (unlocked plus locked paths);
    WalletUnknown when busctl fails or answers something else. Only the count leaves here."""
    data = wallet_call("call", WALLET, WALLET_SERVICE_PATH, WALLET_SERVICE, "SearchItems",
                       "a{ss}", "--", "2", "application", "lantern", "serial", serial,
                       want="aoao")
    if not (isinstance(data, list) and len(data) == 2
            and all(isinstance(d, list) and all(isinstance(p, str) for p in d) for d in data)):
        raise WalletUnknown("an answer this tool can't read")
    return len(data[0]) + len(data[1])


def cmd_saved_pins(a):
    """Plan 7: whether KDE Wallet is open, then each serial's saved-PIN item count (counts
    only: never a path, a label or a secret). A locked wallet is never searched."""
    bad = [s for s in a.serials if not SERIAL_WORD.fullmatch(s)]
    if bad:
        raise Refused(f"not a serial: {len(bad)} argument(s); nothing read")
    try:
        locked = wallet_locked()
    except WalletUnknown as e:
        print(f"wallet: UNKNOWN ({e}); nothing searched")
        return 2
    if locked:
        print("wallet: LOCKED (nothing searched; Lantern can neither use nor save a PIN "
              "while it is locked)")
        return 1
    print("wallet: open")
    rc = 0
    for s in a.serials:
        try:
            print(f"{s}: {saved_count(s)} saved")
        except WalletUnknown as e:
            print(f"{s}: UNKNOWN ({e})")
            rc = 2
    return rc


def cmd_mark(a):
    stamp = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
    path(f"mark-{a.name}.txt").write_text(stamp + "\n")
    print(f"MARKED: {a.name} = {stamp}")
    return 0


def cmd_choices(a):
    """Each recorded phone's on/off choice now, against step 1."""
    phones, why = status()
    if phones is None and why != NOT_RUNNING:
        print(f"UNKNOWN: {why}")
        return 2
    unit_was = unit_recorded()["active"]
    if phones is None and unit_was == "active":
        print("DIFFERENT: lanternd is not running; step 1 found it active")
        return 1
    devs = attached()
    rc = 0
    for d in recorded_phones():
        s, c = d["serial"], d["choice"]
        now = flags(s) or {"off": False, "live": False}
        want_off = d["flags"]["off"] if c == "unplugged" else c == "off"
        want_live = c == "live"
        want_state = None if c == "unplugged" else {"live": "ready", "waiting": "waiting",
                                                    "off": "off"}[c]
        state = (NOT_RUNNING if phones is None else
                 (phones.get(s) or {}).get("state", "not listed"))
        ok = now["off"] == want_off and now["live"] == want_live and (
            phones is None or want_state is None or state == want_state) and (
            c == "unplugged" or s in devs)
        print(f"{s}: {'AS FOUND' if ok else 'DIFFERENT'}: step 1 {c}; now {state}, "
              f"{'attached' if s in devs else 'not attached'}, off={now['off']} "
              f"live={now['live']}")
        if not ok:
            rc = 1
            print(f"  {action_back(s, c, now)}")
    return rc


def action_back(serial, choice, now):
    """The one action that gets SERIAL back to step 1's choice from where it is now."""
    if choice in ("waiting", "unplugged") and now["off"] and not now["live"]:
        return (f"LESS CONNECTED: switched off, step 1 found it {choice}. To get it back: when "
                f"he wants that phone, check its row in Lantern's tray (or `lantern connect "
                f"{serial}`); it then asks on plug-in again once it has been unplugged for "
                "more than 10 s.")
    if choice == "live":
        return f"To get it back: `lantern connect {serial}` (it was connected at step 1)."
    if choice == "off":
        return f"To get it back: `lantern disconnect {serial}` (it was switched off at step 1)."
    return "Tell him how it differs; no command is run for it."


# ---- writes -----------------------------------------------------------------------------------

def phone_write(serial, command, key, ns, want):
    """Guard, write, read back the whole value: True when it reads back as `want`."""
    write_guard(serial)  # right before the write
    code, _, err = shell(serial, command)
    if code != 0:
        print(f"MISMATCH: {serial} {key}: the write failed ({first(err, f'adb exit {code}')})")
        return False
    now = read_setting(serial, ns, key)
    if now == want:
        print(f"OK: {serial} {key} reads back his value")
    else:  # never the values: keyboard ids name his apps
        print(f"MISMATCH: {serial} {key} reads back a different value (his is in "
              f"{path(serial + '.json')})")
    return now == want


def cmd_put_back(a):
    """9d: each of his three settings that differs from step 1 is put back to his value, one
    at a time, each write guarded and read back."""
    serial = a.serial
    his = recorded_values(serial)["settings"]
    for _, key in KEYS:
        if holds_lantern(key, his[key]):
            raise Refused(f"{serial}'s recorded {key} holds the Lantern keyboard; nothing written")
    write_guard(serial)
    ok = True
    for ns, key in (ENABLED_IMES, DEFAULT_IME, STAY):
        now = read_setting(serial, ns, key)
        if now == his[key]:
            print(f"SAME: {serial} {key}")
            continue
        v = his[key]
        if v == "null":
            command = f"settings delete {ns} {key}"
        elif key == ENABLED_IMES[1] and clean(now) == (v, True):
            command = f"ime disable {q(IME)}"  # only Lantern's entry differs
        elif key == DEFAULT_IME[1]:
            command = f"ime set {q(v)}"
        else:
            command = f"settings put {ns} {key} {q(v)}"
        ok &= phone_write(serial, command, key, ns, v)
    return 0 if ok else 1


def cmd_connect(a):
    code, _, err = run("lantern", "connect", a.serial)
    if code != 0:
        print(f"NOT CONNECTED: lantern connect {a.serial}: {first(err, f'exit {code}')}")
        return 1
    return 0 if settle(a.serial, "ready", a.secs) else 1


def cmd_disconnect(a):
    code, _, err = run("lantern", "disconnect", a.serial)
    if code != 0:
        print(f"NOT DISCONNECTED: lantern disconnect {a.serial}: {first(err, f'exit {code}')}")
        return 1
    if not settle(a.serial, "off", a.secs):
        return 1
    return cmd_wait_released(argparse.Namespace(serials=[a.serial], secs=a.secs))


def cmd_restore_flags(a):
    """9b, lanternd running: each phone's `off` as step 1 found it. A phone step 1 found off is
    disconnected; a phone step 1 found live that reads off now is connected; a phone step 1
    found waiting (or unplugged and not off) that reads off now is left off (only Connect
    clears `off`, and it is never run for a phone that wasn't live)."""
    phones, why = status()
    if phones is None:
        print(f"UNKNOWN: {why}")
        return 2
    devs = attached()
    rc = 0
    for d in recorded_phones():
        s, c = d["serial"], d["choice"]
        now = flags(s) or {"off": False, "live": False}
        want_off = d["flags"]["off"] if c == "unplugged" else c == "off"
        if want_off and not now["off"]:
            run("lantern", "disconnect", s)
            ok = (flags(s) or {}).get("off") and (s not in devs or settle(s, "off", 60))
            print(f"{s}: {'SET OFF' if ok else 'NOT SET OFF'} (step 1 {c})")
            rc = rc if ok else 1
        elif not want_off and now["off"] and c == "live":
            if s not in devs:
                print(f"{s}: NOT ATTACHED: step 1 found it live; plug it in, then run this again")
                rc = 1
                continue
            run("lantern", "connect", s)
            ok = settle(s, "ready", 120)
            print(f"{s}: {'CONNECTED' if ok else 'NOT CONNECTED'} (step 1 live)")
            rc = rc if ok else 1
        elif not want_off and now["off"]:
            print(f"{s}: LEFT OFF (step 1 {c}; nothing but Connect clears it)")
            print(f"  {action_back(s, c, now)}")
            rc = 1
        else:
            print(f"{s}: AS RECORDED (step 1 {c}, off={now['off']})")
    return rc


def cmd_prepare_stop(a):
    """9c's fallback when the tray can't be reached: a stop keeps `live`, so a phone step 1
    did not find live but that has `live` now is disconnected first (it ends switched off: the
    less-connected state). Then stop lanternd with systemctl."""
    rc = 0
    for d in recorded_phones():
        s, c = d["serial"], d["choice"]
        now = flags(s) or {"off": False, "live": False}
        if c != "live" and now["live"]:
            run("lantern", "disconnect", s)
            after = flags(s) or {}
            ok = after.get("off") and not after.get("live")
            print(f"{s}: {'DISCONNECTED' if ok else 'NOT DISCONNECTED'} (step 1 {c}; a stop "
                  "would keep its live flag)")
            if ok:
                print(f"  {action_back(s, c, after)}")
            rc = rc if ok else 1
        else:
            print(f"{s}: NOTHING TO DO (step 1 {c}, live={now['live']})")
    return rc


def cmd_reconnect(a):
    """9h, after lanternd was started again: each phone settles in what its flags give, then
    `lantern connect` only for the phones step 1 found live. A phone step 1 did not find live
    that connects by itself is disconnected (less connected; the action back is printed)."""
    devs = attached()
    rc = 0
    for d in recorded_phones():
        s, c = d["serial"], d["choice"]
        if s not in devs:
            print(f"{s}: NOT ATTACHED (step 1 {c}); left alone")
            rc = rc if c == "unplugged" else 1
            continue
        now = flags(s) or {"off": False, "live": False}
        want = "ready" if now["live"] else "off" if now["off"] else "waiting"
        settle(s, want, a.secs)
        phones, why = status()
        if phones is None:
            print(f"UNKNOWN: {why}")
            return 2
        state = (phones.get(s) or {}).get("state", "not listed")
        if c == "live" and state != "ready":
            run("lantern", "connect", s)
            ok = settle(s, "ready", 120)
            print(f"{s}: {'CONNECTED' if ok else 'NOT CONNECTED'} (step 1 live)")
            rc = rc if ok else 1
        elif c != "live" and state in BUSY:
            run("lantern", "disconnect", s)
            after = flags(s) or {"off": False, "live": False}
            ok = after["off"] and not after["live"] and settle(s, "off", a.secs)
            print(f"{s}: {'DISCONNECTED' if ok else 'NOT DISCONNECTED'} (step 1 {c}, but it "
                  "connected by itself)")
            print(f"  {action_back(s, c, after)}" if ok else
                  f"  It is still connected: run `disconnect {s}`; if that fails too, tell him.")
            rc = 1
        else:
            print(f"{s}: {state.upper()} (step 1 {c})")
    return rc


def cmd_undo_probe(a):
    """3c: `lantern undo-setup` (no --serial) right after `adb kill-server`, with lanternd
    running as the guard: it must refuse within seconds and run no phone step."""
    if lantern_vars():
        raise Refused("LANTERN_ variables are set in the systemd user environment (run `env`)")
    phones, why = status()
    if phones is None:
        raise Refused(f"lanternd must be running (the guard): {why}; nothing run")
    run("adb", "kill-server")
    phones, why = status()  # the guard again, right before the destructive command
    if phones is None:
        raise Refused(f"lanternd stopped answering ({why}); undo-setup not run")
    t = time.monotonic()
    code, out, err = run("lantern", "undo-setup", timeout=60)
    took = time.monotonic() - t
    text = out + err
    for line in text.splitlines():
        print(f"  | {line}")
    if any(m in text for m in PHONE_STEP):
        print("PHONE STEP RAN: a phone step of undo-setup ran; stop and check the phones")
        return 1
    if code == 1 and took < 10 and ("several phones connected" in text
                                     or "stop lanternd first" in text):
        print(f"REFUSED AS EXPECTED after {took:.1f} s (exit 1, no phone step)")
        return 0
    print(f"UNEXPECTED: exit {code} after {took:.1f} s")
    return 1


def cmd_reboot(a):
    """Step 8: reboots SERIAL only while no session can be live there (lanternd lists it off,
    the phone released), checked right before; then waits for it to boot."""
    phones, why = status()
    state = (phones or {}).get(a.serial, {}).get("state")
    if state != "off":
        raise Refused(f"lanternd lists {a.serial} {state or why}, not off; not rebooted")
    write_guard(a.serial)
    run("adb", "-s", a.serial, "reboot")
    return cmd_wait_boot(argparse.Namespace(serial=a.serial, secs=a.secs))


def cmd_wait_boot(a):
    def gone():
        code, _, _ = shell(a.serial, "getprop sys.boot_completed", timeout=10)
        return code != 0, None
    left, _, _ = wait_until(60, gone)
    if not left:
        print(f"NOT REBOOTED: {a.serial} still answers on adb after 60 s")
        return 1

    def booted():
        code, out, _ = shell(a.serial, "getprop sys.boot_completed", timeout=10)
        return code == 0 and out.strip() == "1", None
    done, _, took = wait_until(a.secs, booted)
    print(f"BOOTED: {a.serial} after {took:.0f} s" if done else
          f"NOT BOOTED after {a.secs:.0f} s: {a.serial}")
    return 0 if done else 1


def cmd_run(a):
    """Runs a command with the clean environment (and its output also in --log in the backup
    directory). Gated commands (`systemctl --user stop`) stay visible in the command line."""
    argv = a.argv[1:] if a.argv[:1] == ["--"] else a.argv
    if not argv:
        raise Refused("nothing to run (put the command after --)")
    log = open(path(a.log), "a") if a.log else None
    try:
        p = subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                             env=clean_env())
        with p.stdout:
            for line in p.stdout:
                sys.stdout.write(line)
                sys.stdout.flush()
                if log:
                    log.write(line)
                    log.flush()
        rc = p.wait()
    except OSError as e:
        print(f"NOT RUN: {argv[0]}: {e}")
        return 2
    finally:
        if log:
            log.close()
    print(f"EXIT {rc}: {' '.join(argv)}")
    return rc


# ---- main -------------------------------------------------------------------------------------

def parser():
    ap = argparse.ArgumentParser(prog="acc.py", description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--dir", help="the backup directory (else LANTERN_ACC_DIR); outside the "
                                  "repository")
    sub = ap.add_subparsers(dest="cmd", metavar="SUBCOMMAND")

    def add(name, fn, help, *args):
        p = sub.add_parser(name, help=help, description=help)
        for arg in args:
            if isinstance(arg, tuple):
                p.add_argument(*arg[0], **arg[1])
            else:
                p.add_argument(arg)
        p.set_defaults(fn=fn)
        return p
    secs = lambda d: (("--secs",), {"type": float, "default": d, "help": f"default {d}"})  # noqa
    add("record-pc", cmd_record_pc, "step 1: start time, PC backup, unit state (once)")
    add("record", cmd_record, "step 1: one phone's choice, settings, listeners (once)", "serial")
    add("show", cmd_show, "what step 1 recorded for a phone", "serial")
    add("phones", cmd_phones, "what lanternd lists now (read only)")
    add("flags", cmd_flags,
        "each device record's off/live/notif_access/remember_pin/pin_rejected (read only)")
    add("env", cmd_env, "LANTERN_ variables in the systemd user environment (read only)")
    add("attached", cmd_attached, "whether adb lists the phone (read only)", "serial")
    p = add("released", cmd_released, "no helper and no session journal on the phone (read only)")
    p.add_argument("serials", nargs="+")
    p = add("wait-released", cmd_wait_released, "wait until the phones are released (read only)",
            secs(60))
    p.add_argument("serials", nargs="+")
    add("down", cmd_down, "lanternd's socket silent and no lanternd process (read only)")
    p = add("wait-down", cmd_wait_down, "wait until lanternd is down and the phones released "
            "(read only)", secs(60))
    p.add_argument("serials", nargs="+")
    add("settle", cmd_settle, "wait until lanternd lists the phone in a state (read only)",
        "serial", "state", secs(120))
    add("zen", cmd_zen, "the phone's own Do Not Disturb (read only)", "serial")
    add("same3", cmd_same3, "his three settings now against step 1 (read only)", "serial")
    add("heal-check", cmd_heal_check, "3a: the session journal's keyboard originals (read only)",
        "serial")
    add("listeners", cmd_listeners, "his listener list against step 1 (read only)", "serial",
        (("--want-companion",), {"action": "store_true",
                                 "help": "the companion's entry must be listed"}))
    add("post", cmd_post, "the companion's POST_NOTIFICATIONS against step 1 (read only)",
        "serial")
    add("pid", cmd_pid, "whether the companion's process runs (read only)", "serial")
    add("unit", cmd_unit, "lanternd running and Start at login against step 1 (read only)")
    add("toml", cmd_toml, "settings.toml against the backup", (("--put-back",), {
        "action": "store_true", "help": "put the backup's copy back when it differs"}))
    add("pins", cmd_pins, "entries of a phone pinned in Plasma, counts only (read only)",
        "serial")
    add("journal", cmd_journal, "lanternd's journal since step 1, reduced (read only)",
        (("kind",), {"choices": ["access", "click", "user10", "errors", "pin"]}),
        (("--since-mark",), {"help": "since a time written by `mark`"}))
    add("mark", cmd_mark, "write the current time under a name (for journal --since-mark)",
        "name")
    p = add("saved-pins", cmd_saved_pins, "Plan 7: KDE Wallet open or locked, then each "
            "phone's saved-PIN item count, counts only (read only)")
    p.add_argument("serials", nargs="+")
    add("choices", cmd_choices, "each phone's on/off choice against step 1 (read only)")
    add("put-back", cmd_put_back, "9d: put his settings back on a released phone", "serial")
    add("connect", cmd_connect, "lantern connect, then wait for ready", "serial", secs(120))
    add("disconnect", cmd_disconnect, "lantern disconnect, then wait for off and released",
        "serial", secs(60))
    add("restore-flags", cmd_restore_flags, "9b: each phone's off flag as step 1 found it")
    add("prepare-stop", cmd_prepare_stop, "9c fallback: before a systemctl stop")
    add("reconnect", cmd_reconnect, "9h: after the start, connect the phones step 1 found live",
        secs(60))
    add("undo-probe", cmd_undo_probe, "3c: undo-setup must refuse while lanternd runs")
    add("reboot", cmd_reboot, "step 8: reboot a switched-off, released phone", "serial",
        secs(180))
    add("wait-boot", cmd_wait_boot, "wait for a rebooted phone (read only)", "serial", secs(180))
    p = add("run", cmd_run, "run a command with the clean environment", (("--log",), {
        "help": "also append its output to this file in the backup directory"}))
    p.add_argument("argv", nargs=argparse.REMAINDER)
    return ap


READ_ONLY = {"show", "phones", "flags", "env", "attached", "released", "wait-released", "down",
             "wait-down", "settle", "zen", "same3", "heal-check", "listeners", "post", "pid",
             "unit", "pins", "journal", "choices", "wait-boot", "saved-pins"}


def main(argv=None):
    global DIR
    ap = parser()
    a = ap.parse_args(argv)
    if not getattr(a, "fn", None):
        ap.print_help()
        return 2
    bad = env_problems()
    if bad:
        print("BAD ENV: this shell would reach stand-ins, not his phones and lanternd; nothing "
              "run:" + "".join(f"\n  {b}" for b in bad))
        return 2
    d = a.dir or os.environ.get("LANTERN_ACC_DIR")
    if not d:
        print("REFUSED: no backup directory: pass --dir <dir> or set LANTERN_ACC_DIR (outside "
              "the repository)")
        return 2
    DIR = Path(d).expanduser().resolve()
    if DIR == REPO or REPO in DIR.parents:
        print(f"REFUSED: the backup directory {DIR} is inside the repository; its files name "
              "his apps")
        return 2
    try:
        return int(a.fn(a) or 0)
    except Unknown as e:
        print(f"UNKNOWN: {e}")
        return 2
    except Refused as e:
        print(f"REFUSED: {e}")
        return 2
    except Exception as e:  # noqa: BLE001 - a word, never a traceback; no value in it
        print(f"UNKNOWN: `{a.cmd}` stopped on an unexpected {type(e).__name__}; what it did "
              "before that is printed above. Show this to the controller")
        return 2


if __name__ == "__main__":
    sys.exit(main())
