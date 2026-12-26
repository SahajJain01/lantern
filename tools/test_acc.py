#!/usr/bin/env python3
"""Self-tests of tools/acc.py (the device-acceptance run-sheet helper). No real adb, lantern,
systemctl, journalctl or phone is reached: each test builds a fake world in a scratch directory
(fake `adb`, `lantern`, `systemctl`, `journalctl` and a fake suite `python3` on a scratch PATH,
and fake phone commands `settings`, `ime`, `pgrep`, ... that the fake adb runs under a real
`sh -c` with the command line adb would send), records every argument vector, and removes the
directory afterwards. HOME and PATH are changed only inside the test process.

    TMPDIR=$(mktemp -d) python3 -m unittest tools/test_acc.py -v
"""
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("acc", HERE / "acc.py")
acc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(acc)

IME = acc.IME
REAL_RUNTIME_DIR = acc.RUNTIME_DIR  # before setUpModule swaps in a scratch one
GBOARD = "kbd.g/.G"
SWIFT = "kbd.s/.S"
LISTENER = "dev.lantern.companion/dev.lantern.companion.Notifs"
PRIVATE_LISTENER = "net.example.private/.Listener"
X, M = "20e9318", "ZD222LMDFV"

# The fake world: every fake executable imports this module. State is world.json; every call
# is appended to calls.jsonl as {"tool", "argv"} (phone commands as "phone:<name>").
FAKEWORLD = r'''
import json, os, subprocess, sys
WORLD = os.environ["FAKE_WORLD"]
IME = "dev.lantern.companion/.LanternIme"
LISTENER = "dev.lantern.companion/dev.lantern.companion.Notifs"
KEYS = {"global/stay_on_while_plugged_in": "7", "secure/default_input_method": IME}


def load():
    with open(WORLD) as f:
        return json.load(f)


def save(w):
    with open(WORLD, "w") as f:
        json.dump(w, f, indent=1)


def log(tool, argv):
    with open(os.path.join(os.path.dirname(WORLD), "calls.jsonl"), "a") as f:
        f.write(json.dumps({"tool": tool, "argv": argv}) + "\n")


def rec_path(w, s):
    return os.path.join(w["home"], ".local/state/lantern/devices", s + ".json")


def rec(w, s):
    try:
        with open(rec_path(w, s)) as f:
            return json.load(f)
    except FileNotFoundError:
        return None


def set_rec(w, s, **kv):
    r = rec(w, s) or {"serial": s}
    r.update(kv)
    os.makedirs(os.path.dirname(rec_path(w, s)), exist_ok=True)
    with open(rec_path(w, s), "w") as f:
        json.dump(r, f)


def clean(v):
    if v == "null":
        return v
    return ":".join(e for e in v.split(":") if e and e.split(";")[0] != IME)


def start(w, s):
    p = w["phones"][s]
    if p["session"] or not p["attached"]:
        return
    st = p["settings"]
    imes = st["secure/enabled_input_methods"]
    sets = dict(KEYS, **{"secure/enabled_input_methods":
                         (clean(imes) + ":" if clean(imes) not in ("", "null") else "") + IME})
    entries = []
    for k, v in sets.items():
        ns, key = k.split("/")
        orig = st[k] if k != "secure/enabled_input_methods" or w.get("poison") else clean(st[k])
        entries.append({"ns": ns, "key": key, "orig": None if orig == "null" else orig,
                        "set": v})
        st[k] = v
    p["journal"] = {"v": 2, "entries": entries}
    p["session"] = True
    if LISTENER not in p["listeners"].split(":"):
        p["listeners"] = (p["listeners"] + ":" if p["listeners"] not in ("", "null") else "") \
            + LISTENER
    if p["post"] is None:
        p["post"] = "not granted"
    set_rec(w, s, live=True, notif_access=True)


def end(w, s):
    p = w["phones"][s]
    if not p["session"]:
        return
    for e in p["journal"]["entries"]:
        k = e["ns"] + "/" + e["key"]
        if p["settings"][k] == e["set"]:
            p["settings"][k] = "null" if e["orig"] is None else e["orig"]
    p["journal"] = None
    p["session"] = False


def lanternd_start(w):
    w["up"] = True
    w["mainpid"] = w.get("mainpid", 4000) + 1  # a new lanternd run
    pin = w["env"].get("LANTERN_SERIAL")
    for s, p in w["phones"].items():
        r = rec(w, s) or {}
        if pin and s != pin:
            if r.get("live"):
                set_rec(w, s, live=False)  # the start-up rule under LANTERN_SERIAL
            continue
        if not p["attached"]:
            if r.get("live"):
                set_rec(w, s, live=False)
            continue
        if pin == s or r.get("live"):
            start(w, s)


def lanternd_stop(w, clear_live=False):
    for s, p in w["phones"].items():
        if p["session"]:
            if clear_live:
                set_rec(w, s, live=False)
            end(w, s)
    w["up"] = False


def state_of(w, s):
    p, r = w["phones"][s], rec(w, s) or {}
    if s in w.get("status_override", {}):  # a state lanternd reports for a while
        return w["status_override"][s]
    pin = w["env"].get("LANTERN_SERIAL")
    if pin and s != pin:
        return None
    if p["session"]:
        return "ready"
    if not p["attached"]:
        return "unplugged" if rec(w, s) else None
    return "off" if r.get("off") else "waiting"


def mcp_out(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()


def mcp_text(rid, body, error=False, image=None):
    content = ([image] if image else []) + [{"type": "text", "text": json.dumps(body)}]
    mcp_out({"jsonrpc": "2.0", "id": rid, "result": {"content": content, "isError": error}})


def lantern_mcp():
    """A fake `lantern mcp`: JSON-RPC lines on stdin, as the real one answers them (Decision 4:
    a window id only once listed on this connection, an element id only from this connection's
    latest tree of that window). The world's `mcp` holds the windows, the tree's elements, a
    per-tool error and `hang`. Every request is logged as tool `mcp-rpc`."""
    known, latest, snap = set(), {}, 0
    for line in sys.stdin:
        w = load()
        m = w.get("mcp", {})
        req = json.loads(line)
        p = req.get("params") or {}
        log("mcp-rpc", [req.get("method"), p.get("name"), json.dumps(p.get("arguments"))])
        if "id" not in req:
            continue
        if m.get("hang") == "forever":  # a lantern mcp that ignores its stdin's end too
            import time
            time.sleep(60)
        if m.get("hang"):
            continue
        rid = req["id"]
        if req["method"] == "initialize":
            mcp_out({"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": "2025-06-18"}})
            continue
        name, args = p.get("name"), p.get("arguments") or {}
        if name == "connect_phone":
            mcp_out({"jsonrpc": "2.0", "id": rid, "error": {"code": -32602, "message": "x"}})
            continue
        if not w["up"]:
            mcp_text(rid, {"error": "not_connected", "message": "lanternd is not running"}, True)
            continue
        if "window" in args and args["window"] not in known:
            mcp_text(rid, {"error": "no_window", "message": "list windows again"}, True)
            continue
        if name in m.get("errors", {}):
            mcp_text(rid, m["errors"][name], True)
            continue
        wins = m.get("windows", [])
        if name == "list_windows":
            known |= {x["win"] for x in wins}
            mcp_text(rid, {"op": "windows", "windows": wins})
        elif name == "list_phones":
            mcp_text(rid, {"op": "phones", "phones": [
                {"serial": s, "name": "phone", "state": state_of(w, s) or "unplugged",
                 "locked": False, "windows": [x["win"] for x in wins if x["serial"] == s]}
                for s in w["phones"]]})
        elif name == "list_apps":
            mcp_text(rid, {"op": "apps", "serial": args["serial"], "synced": True,
                           "apps": m.get("apps", [])})
        elif name == "open_app":
            win = m.get("open_win", 7)
            if m.get("track"):  # the sheet tests: lanternd's windows outlive this session
                win = max([x["win"] for x in wins] + [6]) + 1
                m["windows"] = wins + [{"win": win, "serial": args["serial"],
                                        "pkg": args["package"], "user": args.get("user", 0),
                                        "label": None, "w": 720, "h": 1440, "opened": True}]
                save(w)
            mcp_text(rid, {"op": "opened", "win": win, "reused": False})
            known.add(win)
        elif name == "close_window":
            known.discard(args["window"])
            if m.get("track"):
                m["windows"] = [x for x in wins if x["win"] != args["window"]]
                save(w)
            mcp_text(rid, {"op": "closed", "win": args["window"]})
        elif name == "read_tree":
            snap += 1
            latest[args["window"]] = snap
            els = [dict(e, id=str(snap) + ":" + str(i)) for i, e in enumerate(m.get("tree", []))]
            mcp_text(rid, {"window": args["window"], "snapshot": snap, "width": 720,
                           "height": 1440, "truncated": False, "elements": els})
        elif name == "screenshot":
            mcp_text(rid, {"window": args["window"], "width": 720, "height": 1440, "scale": 1},
                     image={"type": "image", "mimeType": "image/png", "data": m.get("png", "")})
        # Plan 8b: the bodies are lantern mcp's `render` of each result (open_notification's
        # is open_app's, ruling P4)
        elif name == "unlock_phone":
            body = dict({"serial": args["serial"]}, **m.get("unlock", {"outcome": "unlocked"}))
            mcp_text(rid, body)
        elif name == "read_clipboard":
            clip = m.get("clip", {"text": None, "sensitive": False})
            mcp_text(rid, dict({"serial": args["serial"]}, **clip))
        elif name == "write_clipboard":
            m["clip"] = {"text": args["text"], "sensitive": False}
            save(w)
            mcp_text(rid, {"serial": args["serial"], "written": m.get("written", True)})
        elif name == "list_notifications":
            mcp_text(rid, {"serial": args["serial"], "notifications": m.get("notifs", [])})
        elif name == "open_notification":
            if args.get("key") not in [n.get("key") for n in m.get("notifs", [])]:
                mcp_text(rid, {"error": "no_notification", "message": "list again"}, True)
                continue
            win = m.get("open_win", 7)
            mcp_text(rid, {"op": "opened", "win": win, "reused": m.get("notif_reused", False)})
            known.add(win)
        else:
            e = args.get("element")
            if e is not None and e.split(":")[0] != str(latest.get(args["window"])):
                mcp_text(rid, {"error": "stale_tree", "message": "read the tree again"}, True)
                continue
            mcp_text(rid, {"op": "done", "win": args["window"], "w": 720, "h": 1440})
    return 0


def lantern(argv):
    w = load()
    if argv[:1] == ["mcp"]:
        return lantern_mcp()
    if not w["up"]:
        sys.stderr.write("Error: lanternd is not running (cannot connect to /run/user/x/s)\n")
        return 1
    cmd = argv[0]
    if cmd == "status":
        if w.get("status_garbage"):
            print("not json")
            return 0
        phones = []
        for s in w["phones"]:
            st = state_of(w, s)
            if st:
                ph = {"serial": s, "state": st, "plugged": w["phones"][s]["attached"]}
                if (rec(w, s) or {}).get("off"):
                    ph["off"] = True
                phones.append(ph)
        report = {"phones": phones} if phones else {}
        if w.get("windows"):  # window audio: a window's audio words follow its phone's tick
            wins = []
            for win in w["windows"]:
                win = dict(win)
                now = w["phones"].get(win.get("phone"), {}).get("audio_now") or {}
                if "win_audio" in now:
                    win["audio"] = now["win_audio"]
                wins.append(win)
            report["windows"] = wins
        print(json.dumps(report))
        return 0
    if cmd == "connect":
        s = argv[1]
        set_rec(w, s, off=False)
        start(w, s)
    elif cmd == "disconnect":
        s = argv[1]
        if w.get("disconnect_broken"):  # lanternd answers but the disconnect never lands
            return 0
        set_rec(w, s, off=True, live=False)
        end(w, s)
    elif cmd == "open":  # his own open (window audio W5): a window of that app and user
        user = int(argv[argv.index("--user") + 1]) if "--user" in argv else 0
        phone = argv[argv.index("--phone") + 1] if "--phone" in argv else None
        wins = w.setdefault("windows", [])
        wins.append({"id": len(wins) + 1, "pkg": argv[-1], "user": user, "phone": phone})
    elif cmd == "undo-setup":
        n = sum(p["attached"] for p in w["phones"].values())
        sys.stderr.write("Error: several phones connected (a, b); pass --serial <serial>\n"
                         if n > 1 else "Error: stop lanternd first (systemctl --user stop "
                         "lanternd)\n")
        save(w)
        return 1
    save(w)
    return 0


def systemctl(argv):
    w = load()
    args = [a for a in argv if a != "--user"]
    cmd = args[0]
    if cmd == "is-active":
        print("active" if w["up"] else "inactive")
        return 0 if w["up"] else 3
    if cmd == "is-enabled":
        print(w["enabled"])
        return 0 if w["enabled"] == "enabled" else 1
    if cmd == "show":  # `show -p MainPID --value lanternd`
        print(w.get("mainpid", 4001) if w["up"] else 0)
        return 0
    if cmd == "show-environment":
        print("PATH=/usr/bin:/bin")
        for k, v in w["env"].items():
            print(k + "=" + v)
        return 0
    if cmd == "set-environment":
        for kv in args[1:]:
            k, v = kv.split("=", 1)
            w["env"][k] = v
    elif cmd == "unset-environment":
        for k in args[1:]:
            w["env"].pop(k, None)
    elif cmd == "stop":
        lanternd_stop(w)
    elif cmd == "start":
        if not w["up"]:
            lanternd_start(w)
    elif cmd == "restart":
        lanternd_stop(w)
        lanternd_start(w)
    elif cmd in ("enable", "disable"):
        w["enabled"] = cmd + "d"
    save(w)
    return 0


def adb(argv):
    w = load()
    if w.get("adb_broken"):
        sys.stderr.write("adb: cannot connect to daemon\n")
        return 1
    if argv[0] == "devices":
        print("List of devices attached")
        for s, p in w["phones"].items():
            if p["attached"]:
                print(s + "\tdevice")
        print()
        return 0
    if argv[0] == "kill-server":
        return 0
    s, rest = argv[1], argv[2:]
    p = w["phones"].get(s)
    if not p or not p["attached"]:
        sys.stderr.write("adb: device '" + s + "' not found\n")
        return 1
    if rest[0] == "reboot":
        end(w, s)
        p["reboot_polls"] = 2
        save(w)
        return 0
    if p.get("reboot_polls"):
        p["reboot_polls"] -= 1
        save(w)
        sys.stderr.write("adb: device offline\n")
        return 1
    if rest[0] != "shell":
        return 1
    line = " ".join(rest[1:])  # what adb sends: its arguments joined with spaces
    if w.get("shell_silent"):
        return 0
    import re
    if line.split()[:1] == ["kill"]:  # the phone shell's builtin kill: never run on the PC
        log("phone:kill", line.split()[1:])
        pids = p.get("uia_pids") or []
        if len(line.split()) == 2 and line.split()[1].isdigit() and int(line.split()[1]) in pids \
                and not w.get("kill_fails"):
            pids.remove(int(line.split()[1]))
            save(w)
            return 0
        sys.stderr.write("kill: " + " ".join(line.split()[1:]) + ": No such process\n")
        return 1
    path = ":".join((w["phone_bin"], w["trip"], "/usr/bin", "/bin"))  # tripwire before the PC's
    r = subprocess.run(["/bin/sh", "-c", line], env=dict(os.environ, PATH=path, PHONE=s),
                       capture_output=True, text=True)
    sys.stdout.write(r.stdout)
    sys.stderr.write(r.stderr)
    return r.returncode


# `dumpsys accessibility` as AccessibilityUserState.dump writes it: user 0 with two bound
# services (one entry per line after the first), user 10 with one.
A11Y_DUMP = """ACCESSIBILITY MANAGER (dumpsys accessibility)

currentUserId=0
User state[
     attributes:{id=0, touchExplorationEnabled=false, serviceHandlesDoubleTap=false}
     shortcut key:{}
     Bound services:{Service[label=Private Reader, feedbackType[FEEDBACK_SPOKEN], capabilities=1], 
                     Service[label=net.example.private/.Helper, feedbackType[FEEDBACK_GENERIC]]}
     Enabled services:{{net.example.private/.Reader}, {net.example.private/.Helper}}
     Binding services:{}
     Crashed services:{}
User state[
     attributes:{id=10, touchExplorationEnabled=false}
     Bound services:{Service[label=Work Reader, feedbackType[FEEDBACK_SPOKEN]]}
     Enabled services:{{com.example.work/.Reader}}
]"""


def phone(name, argv):
    w = load()
    s = os.environ["PHONE"]
    p = w["phones"][s]
    st = p["settings"]
    if name == "settings":
        a = argv[2:] if argv[:2] == ["--user", "0"] else argv
        if a[0] == "get" and w.get("start_on_read") == s:
            # a session comes up on the phone while step 1 reads it (its helper journals and
            # switches the settings first; lanternd then lists it ready)
            del w["start_on_read"]
            w.get("status_override", {}).pop(s, None)
            start(w, s)
            save(w)
        if a[0] == "get":
            if a[2] == "enabled_notification_listeners":
                print(p["listeners"])
            else:
                print(st.get(a[1] + "/" + a[2], "null"))
            return 0
        if a[0] == "put":
            if len(a) != 4:
                sys.stderr.write("settings: bad arguments\n")
                return 1
            v = a[3]
            if w.get("mangle_put"):
                v = v[:-1]
            st[a[1] + "/" + a[2]] = v
            if w.get("session_after_write"):
                p["session"] = True
                p["journal"] = {"v": 2, "entries": []}
        elif a[0] == "delete":
            st[a[1] + "/" + a[2]] = "null"
        save(w)
        return 0
    if name == "ime":
        if argv[0] == "set":
            st["secure/default_input_method"] = argv[1]
        elif argv[0] == "disable":
            v = st["secure/enabled_input_methods"]
            st["secure/enabled_input_methods"] = ":".join(
                e for e in v.split(":") if e.split(";")[0] != argv[1]) or "null"
        save(w)
        return 0
    if name == "pgrep":
        if p["session"]:
            print("4321")
            return 0
        return 1
    if name == "ls":
        if argv[:1] == ["-d"]:  # window audio: the helper's cap file
            if p.get("cap") and argv[1] == "/data/local/tmp/lantern-test-audio-cap":
                print(argv[1])
                return 0
            sys.stderr.write("ls: " + argv[1] + ": No such file or directory\n")
            return 1
        if argv[0].startswith("/proc/"):  # procs: the helper's /proc/<pid>/task entries
            for i in range(p.get("threads", 21)):
                print(i + 1)
            return 0
        if p["journal"] is not None:
            print(argv[0])
            return 0
        return 2
    if name == "cat":
        if p["journal"] is None:
            return 1
        print(json.dumps(p["journal"]))
        return 0
    if name == "dumpsys":
        if argv[:1] == ["trust"]:  # Plan 8b: phone-lock reads the (current) user's line only
            seq = p.get("trust_seq")
            t = seq.pop(0) if seq else p.get("trust", "locked" if p.get("locked") else "unlocked")
            if seq is not None:
                save(w)
            if t == "fails":
                sys.stderr.write("Can't find service: trust\n")
                return 1
            flag = {"locked": "1", "unlocked": "0"}.get(t)
            print("Trust manager state:")
            print(' User "Work profile" (id=10, flags=0x1030): trusted=0, trustManaged=0, '
                  "deviceLocked=" + ("0" if flag == "1" else "1") + ", strongAuthRequired=0")
            if flag is not None:
                print(' User "Owner" (id=0, flags=0x13) (current): trusted=0, trustManaged=0, '
                      f"deviceLocked={flag}, strongAuthRequired=0")
            if t == "two_current":  # a dump with two current-user lines: not one sure read
                for f in ("1", "0"):
                    print(' User "Owner" (id=0, flags=0x13) (current): trusted=0, '
                          f"trustManaged=0, deviceLocked={f}, strongAuthRequired=0")
            return 0
        if argv[:1] == ["audio"]:  # window audio: each read is the next tick of the phone
            seq = p.get("audio_seq") or []
            if seq:
                p["audio_now"] = seq.pop(0)
                save(w)
            now = p.get("audio_now") or {"mode": "MODE_NORMAL"}
            if now.get("fails"):
                sys.stderr.write("Can't find service: audio\n")
                return 1
            print("Audio event log: ...")
            print("Actual mode = " + now["mode"])
            print("1 AudioMix, reg:")
            return 0
        if argv[:1] == ["media.audio_policy"]:
            now = p.get("audio_now") or {}
            if now.get("routes_fail"):
                sys.stderr.write("Can't find service: media.audio_policy\n")
                return 1
            print("AudioPolicyManager Dump:")
            print(" Outputs (" + str(len(now.get("outs", [])) + 1) + "):")
            n = 0
            for dev in now.get("outs", []) + ["AUDIO_DEVICE_OUT_TELEPHONY_TX"]:
                n += 1
                active = dev != "AUDIO_DEVICE_OUT_TELEPHONY_TX"
                print("  " + str(n) + ". Port ID " + str(10 + n) + "; \"primary\"")
                print("   Devices: {" + dev + ", @:}")
                print("   Global active count: " + ("1" if active else "0"))
            print(" Inputs (" + str(len(now.get("ins", []))) + "):")
            for i, dev in enumerate(now.get("ins", [])):
                print("  " + str(i + 1) + ". Port ID " + str(40 + i) + ":")
                print("   Devices: {" + dev + ", @:}")
            print("Total Effects CPU: 0.000000 MIPS")
            return 0
        if argv[:1] == ["accessibility"]:
            if p.get("a11y_fails"):
                sys.stderr.write("Can't find service: accessibility\n")
                return 1
            print(p.get("a11y_dump", A11Y_DUMP))
            return 0
        print("Service host:")
        if p["post"] is not None:
            print("Packages:")
            print("  Package [dev.lantern.companion] (1a2b):")
            print("    User 0: ceDataInode=1 installed=true")
            print("      runtime permissions:")
            print("        android.permission.POST_NOTIFICATIONS: granted="
                  + ("true" if p["post"] == "granted" else "false"))
        return 0
    if name == "getprop":
        print("1")
        return 0
    if name == "pidof":
        if argv[:1] == ["uiautomator"]:
            if p.get("uia_pids"):
                print(" ".join(map(str, p["uia_pids"])))
                return 0
            return 1
        if p.get("companion_pid"):
            print(p["companion_pid"])
            return 0
        return 1
    if name == "am":  # the companion's TEST_ACTIVITY broadcast
        if p.get("no_companion"):
            print("Broadcast completed: result=0")
            return 0
        p["test_screen"] = argv[argv.index("enabled") + 1] == "true"
        save(w)
        print("Broadcasting: Intent { act=dev.lantern.companion.TEST_ACTIVITY }")
        print("Broadcast completed: result=1")
        return 0
    if name == "pm" and argv[:2] == ["list", "packages"]:  # window audio: the test apps
        for pkg in p.get("packages", []):
            if not argv[2:] or argv[2] in pkg:
                print("package:" + pkg)
        return 0
    if name == "pm":  # query-activities of the companion's launcher entries
        print("1 activities found:")
        if p.get("test_screen") and not p.get("test_screen_stuck_off"):
            print("  Activity #0: dev.lantern.companion/.TestActivity")
        return 0
    if name == "logcat":
        for t in p.get("test_lines", []):
            print("11-25 10:00:00.000  4000  4000 I LanternTest: " + t)
        return 0
    if name == "input":  # `input keyevent KEYCODE_SLEEP`: the screen off, the phone locked
        p["locked"] = True
        save(w)
        return 0
    return 127


JLINE = None


def journal_entry(w, item):
    """A journal item of the fake world as journalctl's JSON entry: a dict is an entry as given;
    a short-iso line `<time> <host> <ident>[<pid>]: <message>` is an entry of that process, with
    the daemon's command line when the identifier is `lantern`, and the world's invocation."""
    import re
    from datetime import datetime
    if isinstance(item, dict):
        return item
    m = re.match(r"^(\S+) \S+ ([^\[\s]+)\[(\d+)\]: ?(.*)$", item)
    if not m:
        return {"MESSAGE": item}
    when, ident, pid, msg = m.groups()
    us = int(datetime.strptime(when, "%Y-%m-%dT%H:%M:%S%z").timestamp() * 1e6)
    e = {"__REALTIME_TIMESTAMP": str(us), "_PID": pid, "SYSLOG_IDENTIFIER": ident,
         "_COMM": ident, "MESSAGE": msg, "_TRANSPORT": "stdout",
         "_SYSTEMD_INVOCATION_ID": w.get("invocation", "0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f01")}
    if ident == "lantern":
        e["_CMDLINE"] = w["home"] + "/.local/bin/lantern daemon"
    if ident == "systemd":
        e["_TRANSPORT"] = "journal"
    return e


def journalctl(argv):
    w = load()
    if w.get("journal_garbage") and "json" in argv:
        print("this is not json")
        return 0
    for item in w["journal"]:
        if "json" in argv:
            print(json.dumps(journal_entry(w, item)))
        elif isinstance(item, dict):
            print(item.get("_WHEN", "2026-11-23T10:00:00+0700") + " h " +
                  item.get("SYSLOG_IDENTIFIER", "?") + "[" + str(item.get("_PID", "0")) + "]: "
                  + str(item.get("MESSAGE", "")))
        else:
            print(item)
    return 0


def pin_line(w, serial, text):
    w["journal"].append("2026-11-23T10:00:00+0700 h lantern[1]:  INFO lantern::unlock: " + text
                        + ' serial="' + serial + '"')


def pin_item(w, s, on):
    """Sahaj ticks the Remember row and types the PIN once (on), or unticks it (off)."""
    items = w.setdefault("wallet", {}).setdefault("items", {})
    r = rec(w, s) or {"serial": s}
    if on:
        r["remember_pin"] = True
        pin_line(w, s, "remember PIN switched in Lantern on=true")
        items[s] = ["/org/freedesktop/secrets/collection/kdewallet/7"]
        pin_line(w, s, "saved PIN: stored")
    else:
        r.pop("remember_pin", None)
        r.pop("pin_rejected", None)
        pin_line(w, s, "remember PIN switched in Lantern on=false")
        pin_line(w, s, "saved PIN: forgotten count=" + str(len(items.pop(s, []))))
    os.makedirs(os.path.dirname(rec_path(w, s)), exist_ok=True)
    with open(rec_path(w, s), "w") as f:
        json.dump(r, f)


def tick(w, s):
    """Sahaj ticks the Remember row (nothing is saved yet)."""
    set_rec(w, s, remember_pin=True)
    pin_line(w, s, "remember PIN switched in Lantern on=true")


def auto_unlock(w, s):
    """lanternd unlocks the locked phone with its saved PIN (journal lines)."""
    pin_line(w, s, "saved PIN: handed to the session")
    w["journal"].append('2026-11-23T10:00:01+0700 h lantern[1]:  INFO lantern::daemon::ipc: '
                        'unlock result serial="' + s + '" ok=true reason=""')
    pin_line(w, s, "saved PIN: unlocked the phone")
    w["phones"][s]["locked"] = False


def auto_handed(w, s):
    """lanternd hands the saved PIN to the session (no result yet)."""
    pin_line(w, s, "saved PIN: handed to the session")


def auto_result(w, s):
    """That attempt's result arrives: the phone unlocked."""
    w["journal"].append('2026-11-23T10:00:02+0700 h lantern[1]:  INFO lantern::daemon::ipc: '
                        'unlock result serial="' + s + '" ok=true reason=""')
    pin_line(w, s, "saved PIN: unlocked the phone")
    w["phones"][s]["locked"] = False


def suite(argv):
    """The fake `python3 tools/device_test.py`: a pinned run grants POST_NOTIFICATIONS on its
    phone (recording the original), leaves the other phones' live flag cleared, and puts
    lanternd back serving as before; --restore-permissions revokes as the suite does."""
    w = load()
    if argv[-2:] in (["tools/build.py", "all"], ["tools/build.py", "testaudio"]):
        print("BUILT build/x")
        return 0
    if "tools/audio_leak.py" in argv:  # window audio W6: the leak measurement (PC only)
        print("tone=1000 leak_without=-40.0 leak_with=-70.0 reduction=30.0 floor=-80.0")
        print(w.get("leak", "PASS"))
        return {"PASS": 0, "FAIL": 1, "NO_LEAK": 5}.get(w.get("leak", "PASS"), 3)
    if argv[-2:] == ["tools/build.py", "install"]:  # restarts lanternd, enables the unit
        lanternd_stop(w)
        lanternd_start(w)
        w["enabled"] = "enabled"
        save(w)
        print("installed")
        return 0
    state_file = os.path.join(w["home"], ".local/state/lantern-device-test/state.json")
    try:
        with open(state_file) as f:
            state = json.load(f)
    except FileNotFoundError:
        state = {}
    posts = state.setdefault("post_notifications", {})
    if "--restore-permissions" in argv:
        rc = 0
        for s in list(posts):
            if w["up"] and state_of(w, s) != "off":
                print(s + ": REFUSED")
                rc = 1
                continue
            if not posts[s]:
                w["phones"][s]["post"] = "not granted"
            del posts[s]
    else:
        pin = os.environ.get("LANTERN_SERIAL") or "20e9318"
        serials = list(w["phones"]) if "--pair" in argv else [pin]
        for s in serials:
            p = w["phones"][s]
            if not p["attached"]:
                continue
            set_rec(w, s, off=False)
            start(w, s)
            if s not in posts:
                posts[s] = p["post"] == "granted"
            p["post"] = "granted"
        # the pinned run's restarts: every other phone loses its session and its live flag
        for s in w["phones"]:
            if s not in serials and w["phones"][s]["session"]:
                end(w, s)
                set_rec(w, s, live=False)
        if argv[-2:] == ["--only", "43"]:
            # item 43: the row on, one typed PIN saved, two automatic unlocks, the row off and
            # the item forgotten (the journal lines lanternd writes; the wallet ends empty)
            pin_item(w, pin, on=True)
            pin_item(w, pin, on=False)
        rc = 0
        print("1/1 PASS")
    os.makedirs(os.path.dirname(state_file), exist_ok=True)
    with open(state_file, "w") as f:
        json.dump(state, f)
    save(w)
    return rc


def busctl(argv):
    """The desktop's Secret Service as `busctl --user --auto-start=no --json=short` answers it:
    `ReadAlias("default")`, the aliased collection's `Locked` property (any other path is an
    unknown object) and `SearchItems` (item paths, unlocked then locked)."""
    w = load()
    wl = w.get("wallet", {})
    alias = wl.get("alias", "/org/freedesktop/secrets/collection/login")
    if wl.get("no_service") and "org.freedesktop.secrets" in argv:
        sys.stderr.write("Call failed: The name org.freedesktop.secrets was not provided by any "
                         ".service files\n")
        return 1
    if "ReadAlias" in argv:
        if wl.get("alias_garbage"):
            print("o \"" + alias + "\"")  # the text format, not JSON
            return 0
        # Real busctl wraps a call's out-arguments in a list.
        print(json.dumps({"type": "o", "data": [alias]}))
        return 0
    if "get-property" in argv:
        if "org.freedesktop.secrets" in argv and argv[argv.index("get-property") + 2] != alias:
            sys.stderr.write("Failed to get property Locked: Unknown object\n")
            return 1
        if wl.get("property_fails"):
            sys.stderr.write("Failed to get property Locked: Access denied\n")
            return 1
        if wl.get("property_garbage"):
            print("b true")  # the text format, not JSON
            return 0
        print(json.dumps({"type": "b", "data": wl.get("locked", False)}))
        return 0
    if "SearchItems" in argv:
        s = argv[-1]
        if s in wl.get("search_fails", []):
            sys.stderr.write("Call failed: Access denied\n")
            return 1
        if s in wl.get("search_garbage", []):
            print(json.dumps({"type": "ao", "data": ["/org/freedesktop/secrets/x/1"]}))
            return 0
        print(json.dumps({"type": "aoao", "data": [wl.get("items", {}).get(s, []),
                                                   wl.get("locked_items", {}).get(s, [])]}))
        return 0
    sys.stderr.write("fake busctl: not modelled\n")
    return 1


def loginctl(argv):
    """logind's sessions as `loginctl list-sessions --no-legend` and `show-session ID -p …`
    print them. The world's `sessions` (default: one wayland session of this uid, unlocked);
    `lock_after` N: the graphical sessions read LockedHint=yes from the Nth show-session on."""
    w = load()
    uid = str(os.getuid())
    sessions = w.get("sessions", [{"id": "2", "User": uid, "Type": "wayland",
                                   "LockedHint": "no"}])
    if w.get("loginctl_fails"):
        sys.stderr.write("Failed to connect to bus: No such file or directory\n")
        return 1
    if argv[:1] == ["list-sessions"]:
        for x in sessions:
            print("  " + x["id"] + " " + x["User"] + " u seat0 tty2")
        return 0
    if argv[:1] == ["show-session"]:
        x = [x for x in sessions if x["id"] == argv[1]][0]
        if "lock_after" in w:
            w["lock_after"] -= 1
            save(w)
            if w["lock_after"] <= 0 and x["Type"] in ("wayland", "x11"):
                x = dict(x, LockedHint="yes")
        for k in argv[2:]:
            if k != "-p" and k in x:
                print(k + "=" + x[k])
        return 0
    return 1


def pactl(argv):
    """PipeWire's pulse server as `pactl` answers the window-audio reads: the default sink and
    source, the module list, the streams' long lists and the short source list. `rig` holds
    what a run of the suite's audio rig left; Sahaj's own nodes are always there."""
    w = load()
    pa = w.get("pactl", {})
    if pa.get("fails"):
        sys.stderr.write("Connection failure: Connection refused\n")
        return 1
    rig = pa.get("rig", {})
    if argv[:1] == ["get-default-sink"]:
        print(pa.get("sink", "alsa_output.pci-0000_00_1f.3.analog-stereo"))
        return 0
    if argv[:1] == ["get-default-source"]:
        print(pa.get("source", "alsa_input.pci-0000_00_1f.3.analog-stereo"))
        return 0
    if argv == ["list", "short", "modules"]:
        print("536870912\tlibpipewire-module-protocol-pulse\t")
        print("4\tmodule-null-sink\tsink_name=lantern-test-sinkhole")  # not a test node
        for i, kind in enumerate(rig.get("modules", [])):
            print(str(20 + i) + "\tmodule-pipe-" + kind + "\t" + kind + "_name=lantern-test-"
                  + kind + " file=/run/user/1000/lantern-test-audio/" + kind + ".fifo")
        return 0
    if argv in (["list", "sink-inputs"], ["list", "source-outputs"]):
        kind = "sound" if argv[1] == "sink-inputs" else "mic"
        print("Sink Input #77\n\tProperties:\n\t\tnode.name = \"Firefox\"")
        for n in rig.get(kind, []):
            print("Sink Input #" + str(80 + n) + "\n\tProperties:\n\t\tmedia.name = \"x\"")
            print("\t\tnode.name = \"lantern-" + kind + "-" + str(n) + "\"")
        return 0
    if argv == ["list", "short", "sources"]:
        print("50\talsa_input.pci-0000_00_1f.3.analog-stereo\tPipeWire\ts16le 2ch 48000Hz\tIDLE")
        if rig.get("echo"):
            print("51\tlantern.echo-cancel.source\tPipeWire\tfloat32le 1ch 48000Hz\tIDLE")
        return 0
    sys.stderr.write("fake pactl: not modelled\n")
    return 1


def pgrep(argv):
    """`pgrep -af <pattern>`: the world's next answer (a matching process or none)."""
    w = load()
    seq = w.get("pgrep_seq") or []
    hit = seq.pop(0) if seq else w.get("pgrep_default", False)
    save(w)
    if hit == "fails":
        return 2
    if hit == "self":  # only the process that asks (acc itself, in-process here)
        print(str(os.getpid()) + " python3 tools/acc.py wait-free --serial X -- python3 x.py")
        return 0
    if hit:
        print("31337 python3 /home/x/.hermes/scripts/tcs_login.py")
        return 0
    return 1


def main(tool):
    argv = sys.argv[1:]
    log(tool, argv)
    if tool.startswith("phone:"):
        sys.exit(phone(tool[6:], argv))
    sys.exit({"adb": adb, "lantern": lantern, "systemctl": systemctl, "journalctl": journalctl,
              "python3": suite, "busctl": busctl, "loginctl": loginctl, "pactl": pactl,
              "pgrep": pgrep}[tool](argv))
'''

INPROC = ("adb", "lantern", "systemctl", "journalctl", "busctl", "python3", "loginctl", "pactl",
          "pgrep")
PHONE_TOOLS = ("settings", "ime", "pgrep", "ls", "cat", "dumpsys", "getprop", "pidof", "input",
               "am", "pm", "logcat")


def phone_state(stay="0", default=GBOARD, enabled=f"{GBOARD};-921088104;77:{SWIFT}",
                attached=True, listeners=PRIVATE_LISTENER, post="not granted"):
    return {"attached": attached, "session": False, "journal": None, "listeners": listeners,
            "post": post, "settings": {"global/stay_on_while_plugged_in": stay,
                                       "secure/default_input_method": default,
                                       "secure/enabled_input_methods": enabled,
                                       "global/zen_mode": "0"}}


# The stand-ins' interpreter: this process's own binary. Not sys.executable: Python started
# without PATH (`env -i python3 ...`) leaves that empty, and an empty `#!` line made every
# stand-in fail to start, so Python's subprocess went on down PATH to the PC's own tool.
PYTHON = os.path.realpath("/proc/self/exe")


class World:
    """A scratch fake world; `with World(...) as w:` runs acc in it (in-process)."""

    def __init__(self, phones=None, up=True, enabled="enabled", tripwire=False):
        self.tripwire = tripwire  # this test means to reach the tripwire
        self.trip_mark = None
        # the kernel reads 255 bytes of a `#!` line; a stand-in that can't start must not be
        # possible (the tripwire would catch it, but the test would mean nothing)
        assert os.path.isabs(PYTHON) and os.access(PYTHON, os.X_OK) and len(PYTHON) < 200, PYTHON
        assert TRIP, "World needs the tripwire (setUpModule)"
        self.root = Path(tempfile.mkdtemp(prefix="acc-selftest-")).resolve()
        self.bin, self.phone_bin = self.root / "bin", self.root / "phone"
        self.home, self.dir = self.root / "home", self.root / "home/acceptance"
        for d in (self.bin, self.phone_bin, self.home):
            d.mkdir(parents=True)
        (self.bin / "fakeworld.py").write_text(FAKEWORLD)
        for tool, where in [(t, self.bin) for t in ("adb", "lantern", "systemctl", "journalctl",
                                                     "python3", "busctl", "loginctl", "pactl",
                                                     "pgrep")] + \
                [(f"phone:{t}", self.phone_bin) for t in PHONE_TOOLS]:
            f = where / tool.split(":")[-1]
            f.write_text(f"#!{PYTHON}\nimport sys\nsys.path.insert(0, {str(self.bin)!r})"
                         f"\nimport fakeworld\nfakeworld.main({tool!r})\n")
            f.chmod(0o755)
        self.world = self.root / "world.json"
        self.save({"up": up, "enabled": enabled, "env": {}, "home": str(self.home), "trip": TRIP,
                   "phone_bin": str(self.phone_bin), "journal": [],
                   "phones": phones if phones is not None else {X: phone_state()}})
        self.patches = []

    def load(self):
        return json.loads(self.world.read_text())

    def save(self, w):
        self.world.write_text(json.dumps(w, indent=1))

    def update(self, fn):
        w = self.load()
        fn(w)
        self.save(w)

    def phone(self, s):
        return self.load()["phones"][s]

    def record(self, s, **flags):
        d = self.home / ".local/state/lantern/devices"
        d.mkdir(parents=True, exist_ok=True)
        (d / f"{s}.json").write_text(json.dumps(dict({"serial": s}, **flags)))

    def flags(self, s):
        p = self.home / ".local/state/lantern/devices" / f"{s}.json"
        r = json.loads(p.read_text()) if p.exists() else {}
        return {k: bool(r.get(k, False)) for k in ("off", "live")}

    def calls(self):
        f = self.root / "calls.jsonl"
        return [json.loads(l) for l in f.read_text().splitlines()] if f.exists() else []

    def clear_calls(self):
        (self.root / "calls.jsonl").unlink(missing_ok=True)

    def fake(self, fn, *args):
        """Runs one of fakeworld's model functions on the world (Sahaj's actions)."""
        spec = importlib.util.spec_from_file_location("fw", self.bin / "fakeworld.py")
        fw = importlib.util.module_from_spec(spec)
        with mock.patch.dict(os.environ, {"FAKE_WORLD": str(self.world)}):
            spec.loader.exec_module(fw)
            w = fw.load()
            getattr(fw, fn)(w, *args)
            fw.save(w)

    def quit(self):
        """Sahaj clicks Quit Lantern in the tray: every wanted phone's live cleared, every
        session ends, lanternd exits."""
        self.fake("lanternd_stop", True)

    def acc(self, *argv):
        """(rc, stdout) of `acc.py --dir <scratch> ARGV` run in this world."""
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = acc.main(["--dir", str(self.dir), *argv])
        return rc, out.getvalue()

    def trip_hits(self):
        """The tripwire's catches since this world was entered."""
        return trip_hits()[self.trip_mark:]

    def __enter__(self):
        self.trip_mark = len(trip_hits())
        env = {"PATH": safe_path(self.bin), "HOME": str(self.home),
               "FAKE_WORLD": str(self.world)}
        self.patches = [mock.patch.dict(os.environ, env),
                        mock.patch.object(acc, "POLL", 0.01),
                        # the fake world's HOME and PATH are what BAD ENV refuses; its own
                        # tests are below (test_a_stub_home_or_path_is_refused_first)
                        mock.patch.object(acc, "env_problems", lambda: []),
                        mock.patch.object(acc, "lanternd_pids",
                                          lambda: [4242] if self.load()["up"] else [])]
        for p in self.patches:
            p.start()
        # The PC-side fake tools run in this process (the same code as the scripts in
        # self.bin, which stay for `env …`, the phone's sh and the tests that spawn them):
        # a spawned Python per call made the sheet tests take minutes. acc's argument vectors,
        # exit codes, stdout and stderr are unchanged.
        ns = {"__name__": "fakeworld"}
        exec(compile(FAKEWORLD, str(self.bin / "fakeworld.py"), "exec"), ns)
        real_run = acc.run

        def run(*argv, timeout=30):
            if not argv or argv[0] not in INPROC:
                return real_run(*argv, timeout=timeout)
            out, err = io.StringIO(), io.StringIO()
            old = sys.argv
            sys.argv = [argv[0], *argv[1:]]
            try:
                with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                    ns["main"](argv[0])
                code = 0
            except SystemExit as e:
                code = e.code if isinstance(e.code, int) else (0 if e.code is None else 1)
            finally:
                sys.argv = old
            return code, out.getvalue().replace("\r", ""), err.getvalue().replace("\r", "")

        p = mock.patch.object(acc, "run", run)
        p.start()
        self.patches.append(p)
        return self

    def __exit__(self, *exc):
        for p in reversed(self.patches):
            p.stop()
        shutil.rmtree(self.root, ignore_errors=True)
        if self.trip_mark is None:
            return False
        hits = self.trip_hits()
        # this world's catches are judged here, not again at the module's end
        lines = (Path(TRIP) / "hits.log").read_text().splitlines(True) if hits else []
        if hits:
            (Path(TRIP) / "hits.log").write_text("".join(lines[:self.trip_mark]))
        self.trip_mark = None
        if hits and not self.tripwire:
            raise AssertionError(f"this test reached the PC's own tools: {hits}")
        return False


# The tripwire: every PC tool acc.py or the suite could reach, as a script that records the call
# and fails (exit 97, nothing run). Its directory comes right after a test's own stand-ins on
# every PATH the self-tests build, before /usr/bin and /bin: a stand-in that can't run (a
# Python's subprocess then tries the next PATH entry) or a tool the test didn't stand in for
# lands here, never on the PC's own systemctl, adb or lanternd. The module fails at its end if
# any test reached it without saying so (World(..., tripwire=True)).
TRIP_TOOLS = ("adb", "lantern", "systemctl", "journalctl", "busctl", "loginctl", "python3",
              "python", "notify-send", "kdialog", "gdbus", "dbus-send", "qdbus", "qdbus6",
              "secret-tool", "kwallet-query", "kbuildsycoca6", "kwriteconfig6", "kreadconfig6",
              "scrcpy", "pkill", "pactl", "pgrep", "pw-cat", "pw-link", "pipewire",
              "systemd-run", "pw-record", "pw-play", "parec", "paplay", "spectacle",
              "ydotool", "xdotool", "kwin_wayland", "swaymsg")
TRIP = ""  # the tripwire's directory (setUpModule makes it)
TRIP_EXIT = 97
_module_patches = []


def trip_hits():
    """[tool, *args] of every call the tripwire caught so far."""
    f = Path(TRIP) / "hits.log"
    return [l.split("\x1f") for l in f.read_text().splitlines()] if f.exists() else []


def safe_path(*dirs):
    """PATH for a test's own stand-in directories: them, the tripwire, then the system."""
    return ":".join([*map(str, dirs), TRIP, "/usr/bin", "/bin"])


def setUpModule():
    global TRIP
    TRIP = tempfile.mkdtemp(prefix="acc-tripwire-")
    hits = Path(TRIP) / "hits.log"
    assert os.path.isabs(PYTHON) and os.access(PYTHON, os.X_OK) and len(PYTHON) < 200, PYTHON
    for tool in TRIP_TOOLS:
        f = Path(TRIP) / tool
        f.write_text(f"#!{PYTHON}\nimport sys\n"
                     f"with open({str(hits)!r}, 'a') as f:\n"
                     f" f.write('\\x1f'.join([{tool!r}, *sys.argv[1:]]) + '\\n')\n"
                     f"print(\"TRIPWIRE: an acc self-test reached the PC's own {tool}; nothing ran\","
                     f" file=sys.stderr)\nsys.exit({TRIP_EXIT})\n")
        f.chmod(0o755)
    # Self-contained even under env -i: complete this before the first exec.
    # clean_env strips XDG homes, so scratch HOME is also a necessary backstop.
    keys = ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME",
            "XDG_CACHE_HOME", "XDG_RUNTIME_DIR")
    isolated = {key: str(Path(TRIP) / key.lower()) for key in keys}
    for directory in isolated.values():
        Path(directory).mkdir(mode=0o700)
    rt = isolated["XDG_RUNTIME_DIR"]
    env = {key: value for key, value in os.environ.items()
           if not key.startswith("LANTERN_") and key not in (
               "SYSTEMD_EXEC_PID", "ADB_SERVER_SOCKET", "ANDROID_ADB_SERVER_PORT",
               "ANDROID_HOME", "ANDROID_SDK_ROOT")}
    env.update(isolated, PATH=safe_path(),
               DBUS_SESSION_BUS_ADDRESS=f"unix:path={rt}/bus",
               DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={rt}/system-bus")
    _module_patches[:] = [mock.patch.dict(os.environ, env, clear=True),
                         mock.patch.object(acc, "RUNTIME_DIR", rt)]
    for p in _module_patches:
        p.start()


def tearDownModule():
    for p in reversed(_module_patches):
        p.stop()
    hits = trip_hits()
    shutil.rmtree(TRIP, ignore_errors=True)
    if hits:
        raise AssertionError(f"acc self-tests reached the PC's own tools: {hits}")


WRITE_VERBS = {
    "phone:settings": lambda a: bool({"put", "delete"} & set(a)),
    "phone:am": lambda a: True,  # the test screen's TEST_ACTIVITY broadcast
    "phone:ime": lambda a: a[:1] in (["set"], ["disable"], ["enable"]),
    "adb": lambda a: "reboot" in a or "kill-server" in a or "install" in a or "uninstall" in a,
    # `lantern mcp` itself: its tools/calls are judged one by one (mcp-rpc)
    "lantern": lambda a: a[:1] not in (["status"], ["mcp"]),
    "mcp-rpc": lambda a: a[0] == "tools/call" and a[1] not in (
        "list_phones", "list_apps", "list_windows", "read_tree", "screenshot",
        "list_notifications"),
    "systemctl": lambda a: not set(a) & {"is-active", "is-enabled", "show-environment", "show"},
    "phone:kill": lambda a: True,
    "loginctl": lambda a: a[:1] not in (["list-sessions"], ["show-session"]),
    "python3": lambda a: True,
    # only a property read (the wallet's Locked, the PC's Do Not Disturb) and SearchItems
    "busctl": lambda a: not ("get-property" in a
                             or "call" in a and ("SearchItems" in a or "ReadAlias" in a)),
}


def writes(calls):
    return [c for c in calls if WRITE_VERBS.get(c["tool"], lambda a: False)(c["argv"])]


def two_phones(**kw):
    return {X: phone_state(**kw), M: phone_state(**kw)}


class NoRealToolTests(unittest.TestCase):
    """No self-test reaches the PC's own tools, his session bus or his lanternd."""

    def test_module_isolates_missing_and_inherited_environment_before_first_exec(self):
        # RED target: current module setup only patches acc.RUNTIME_DIR. Removing
        # HOME/XDG/cache/dead-bus/PATH setup must fail without ever spawning a child.
        keys = ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME",
                "XDG_CACHE_HOME", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS",
                "DBUS_SYSTEM_BUS_ADDRESS")
        for inherited in (False, True):
            with self.subTest(inherited=inherited):
                env = dict(os.environ)
                for key in keys:
                    env.pop(key, None)
                env.pop("PATH", None)
                if inherited:
                    env.update({key: str(Path(TRIP) / ("caller-" + key)) for key in keys})
                    env["PATH"] = "/caller-tools:/usr/bin:/bin"
                env["LANTERN_SERIAL"] = "SELFTEST_CALLER"
                with mock.patch.dict(os.environ, env, clear=True), \
                        mock.patch.object(sys, "executable", ""), \
                        mock.patch.object(subprocess, "Popen", side_effect=AssertionError(
                            "module isolation must precede first exec")):
                    before = dict(os.environ)
                    spec = importlib.util.spec_from_file_location("isolated_acc_selftest", __file__)
                    module = importlib.util.module_from_spec(spec)
                    spec.loader.exec_module(module)
                    try:
                        module.setUpModule()
                        root = Path(module.TRIP)
                        self.assertNotIn("LANTERN_SERIAL", os.environ)
                        for key in keys[:6]:
                            self.assertIn(key, os.environ, f"module did not isolate {key}")
                            path = Path(os.environ[key])
                            self.assertTrue(path.is_relative_to(root), (key, path))
                            self.assertTrue(path.is_dir(), (key, path))
                        self.assertEqual(Path(os.environ["XDG_RUNTIME_DIR"]).stat().st_mode & 0o777,
                                         0o700)
                        self.assertEqual(module.acc.RUNTIME_DIR, os.environ["XDG_RUNTIME_DIR"])
                        for key in keys[6:]:
                            address = os.environ[key]
                            self.assertTrue(address.startswith("unix:path="), (key, address))
                            path = Path(address.removeprefix("unix:path="))
                            self.assertTrue(path.is_relative_to(root), (key, path))
                            self.assertFalse(path.exists())
                        first = Path(os.environ["PATH"].split(os.pathsep)[0])
                        self.assertTrue(first.is_relative_to(root), first)
                        for name in ("adb", "systemctl", "systemd-run", "lantern", "busctl",
                                     "notify-send", "pactl", "pw-cat", "pw-record", "pw-play"):
                            self.assertTrue(os.access(first / name, os.X_OK), name)
                        self.assertTrue(os.path.isabs(module.PYTHON))
                        self.assertTrue(os.access(module.PYTHON, os.X_OK))
                    finally:
                        module.tearDownModule()
                    self.assertEqual(dict(os.environ), before)

    def test_sheet_shell_children_keep_isolated_environment_and_tripwire(self):
        # A script's subprocess boundary must preserve module sandboxing even
        # when it supplies HOME/PATH explicitly; validation precedes real exec.
        real_run = subprocess.run
        seen = []

        def run(argv, **kwargs):
            env = kwargs["env"]
            self.assertIn(TRIP, env["PATH"].split(os.pathsep))
            for key in ("XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME",
                        "XDG_CACHE_HOME", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS",
                        "DBUS_SYSTEM_BUS_ADDRESS"):
                self.assertEqual(env.get(key), os.environ[key], key)
            seen.append(tuple(argv[:2]))
            return real_run(argv, **kwargs)

        with mock.patch.object(subprocess, "run", run):
            for name in ("test_the_motorola_gate_snippet_says_free_only_when_nothing_holds_the_motorola",
                         "test_the_seed_snippet_writes_exactly_the_disposable_text"):
                with self.subTest(name=name):
                    case = Plan8bSheetTests(name)
                    try:
                        getattr(case, name)()
                    finally:
                        case.doCleanups()
        self.assertTrue(seen)

    def test_every_tripwire_records_argv_and_exits_without_delegating(self):
        # Catch a broken shebang, omitted recorder, success exit or lost marker.
        with World(tripwire=True) as w:
            for tool in TRIP_TOOLS:
                child = subprocess.run([str(Path(TRIP) / tool), "--isolation-probe"],
                                       capture_output=True, text=True, timeout=30)
                self.assertEqual(child.returncode, TRIP_EXIT, (tool, child.stderr))
            self.assertEqual(w.trip_hits(), [[tool, "--isolation-probe"] for tool in TRIP_TOOLS])

    def test_the_stand_ins_run_when_python_was_started_without_a_path(self):
        # `env -i python3 -m unittest ...` leaves sys.executable empty: the stand-ins' `#!` line
        # was empty, none could start, and Python's subprocess went on down PATH to /usr/bin.
        with mock.patch.object(sys, "executable", ""), World() as w:
            rc, out = w.acc("run", "--", "adb", "devices")
            self.assertEqual(rc, 0, out)
            self.assertIn(["devices"], [c["argv"] for c in w.calls() if c["tool"] == "adb"])
            self.assertEqual(w.trip_hits(), [])

    def test_a_stand_in_that_cannot_start_lands_on_the_tripwire_not_the_pc(self):
        with World(tripwire=True) as w:
            (w.bin / "systemctl").write_text("#!\n")  # exec fails (ENOEXEC)
            rc, out = w.acc("run", "--", "systemctl", "--user", "is-active", "lanternd")
            self.assertEqual(rc, TRIP_EXIT, out)
            self.assertIn("TRIPWIRE: an acc self-test reached the PC's own systemctl", out)
            self.assertEqual(w.trip_hits(), [["systemctl", "--user", "is-active", "lanternd"]])

    def test_a_tool_the_world_does_not_stand_in_for_lands_on_the_tripwire(self):
        with World(tripwire=True) as w:
            self.assertEqual(acc.run("secret-tool", "search", "x", "y")[0], TRIP_EXIT)
            self.assertEqual(w.trip_hits(), [["secret-tool", "search", "x", "y"]])

    def test_a_world_whose_test_reached_the_tripwire_unannounced_fails(self):
        with self.assertRaises(AssertionError) as cm:
            with World():
                acc.run("secret-tool", "search", "x", "y")
        self.assertIn("reached the PC's own tools: [['secret-tool', 'search', 'x', 'y']]",
                      str(cm.exception))

    def test_children_get_a_scratch_session_not_his(self):
        env = acc.clean_env()
        real = f"/run/user/{os.getuid()}"
        self.assertNotEqual(env["XDG_RUNTIME_DIR"], real)
        self.assertTrue(env["XDG_RUNTIME_DIR"].startswith(TRIP), env)
        self.assertEqual(env["DBUS_SESSION_BUS_ADDRESS"],
                         f"unix:path={env['XDG_RUNTIME_DIR']}/bus")
        self.assertFalse(Path(env["XDG_RUNTIME_DIR"], "bus").exists())


class AccTests(unittest.TestCase):

    def test_help_lists_every_subcommand_and_marks_read_only_ones(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out), self.assertRaises(SystemExit) as e:
            acc.main(["--help"])
        self.assertEqual(e.exception.code, 0)
        sub = acc.parser()._subparsers._group_actions[0].choices
        for name in sub:
            self.assertIn(name, out.getvalue())
        marked = {n for n, p in sub.items() if "(read only)" in (p.description or "")}
        self.assertEqual(marked, acc.READ_ONLY - {"show"})

    def test_refuses_without_a_backup_directory_or_with_one_in_the_repository(self):
        out = io.StringIO()
        with mock.patch.dict(os.environ, {}, clear=False), contextlib.redirect_stdout(out), \
                mock.patch.object(acc, "env_problems", lambda: []):
            os.environ.pop("LANTERN_ACC_DIR", None)
            self.assertEqual(acc.main(["phones"]), 2)
            self.assertEqual(acc.main(["--dir", str(HERE / "x"), "phones"]), 2)
        self.assertEqual(out.getvalue().count("REFUSED"), 2)
        self.assertIn("inside the repository", out.getvalue())

    def test_the_backup_directory_may_come_from_the_environment(self):
        with World() as w, mock.patch.dict(os.environ, {"LANTERN_ACC_DIR": str(w.dir)}):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(acc.main(["record-pc"]), 0)
            self.assertTrue((w.dir / "t0.txt").exists())

    def test_spawned_processes_get_the_real_session_and_no_scratch_variables(self):
        with mock.patch.dict(os.environ, {"XDG_STATE_HOME": "/scratch/s", "XDG_CONFIG_HOME": "/c",
                                          "XDG_RUNTIME_DIR": "/scratch/rt", "LANTERN_SERIAL": "Q",
                                          "DBUS_SESSION_BUS_ADDRESS": "unix:path=/dead"}):
            env = acc.clean_env()
        # his runtime dir from the uid; the self-tests swap in a scratch one (setUpModule)
        self.assertEqual(REAL_RUNTIME_DIR, f"/run/user/{os.getuid()}")
        rt = acc.RUNTIME_DIR
        self.assertEqual(env["XDG_RUNTIME_DIR"], rt)
        self.assertEqual(env["DBUS_SESSION_BUS_ADDRESS"], f"unix:path={rt}/bus")
        for k in ("XDG_STATE_HOME", "XDG_CONFIG_HOME", "LANTERN_SERIAL"):
            self.assertNotIn(k, env)

    # fix3 item 2 (R2-2): acc.run itself, with a real child process (a tiny fake on PATH).
    def real_child(self, body):
        d = Path(tempfile.mkdtemp(prefix="acc-run-"))
        self.addCleanup(shutil.rmtree, d, True)
        tool = d / "adb"
        tool.write_text(f"#!/bin/sh\n{body}\n")
        tool.chmod(0o755)
        return d

    def test_run_gives_a_real_child_the_clean_environment(self):
        d = self.real_child('env; printf "List of devices attached\\r\\n"')
        with mock.patch.dict(os.environ, {"PATH": safe_path(d), "LANTERN_SERIAL": "Q",
                                          "XDG_STATE_HOME": "/scratch/s",
                                          "DBUS_SESSION_BUS_ADDRESS": "unix:path=/dead"}):
            code, out, err = acc.run("adb", "devices")
        self.assertEqual(code, 0)
        rt = acc.RUNTIME_DIR
        self.assertIn(f"DBUS_SESSION_BUS_ADDRESS=unix:path={rt}/bus\n", out)
        self.assertIn(f"XDG_RUNTIME_DIR={rt}\n", out)
        self.assertNotIn("LANTERN_SERIAL", out)
        self.assertNotIn("XDG_STATE_HOME", out)
        self.assertNotIn("\r", out)  # CRs stripped
        self.assertIn("List of devices attached\n", out)

    def test_a_missing_or_hung_tool_is_a_word_not_a_traceback(self):
        empty = Path(tempfile.mkdtemp(prefix="acc-run-"))
        self.addCleanup(shutil.rmtree, empty, True)
        hung = self.real_child("exec sleep 30")
        real_run = acc.run
        # missing: no adb anywhere on PATH (with /usr/bin on it, a PC that has adb there would
        # run his own); hung: the stand-in first, then the tripwire and the system for `sleep`
        for name, path in (("missing", str(empty)), ("hung", safe_path(hung))):
            with self.subTest(name), World() as w, \
                    mock.patch.dict(os.environ, {"PATH": path}), \
                    mock.patch.object(acc, "run",
                                      lambda *a, timeout=30: real_run(*a, timeout=1)):
                code, out, err = real_run("adb", "devices", timeout=1)
                self.assertIsNone(code)
                self.assertEqual(out, "")
                rc, printed = w.acc("attached", X)
                self.assertEqual(rc, 2, printed)
                self.assertTrue(printed.startswith("UNKNOWN: adb devices: "), printed)
                self.assertNotIn("Traceback", printed)

    def test_hung_fixture_leaves_no_adopted_descendants(self):
        # Exercise the actual missing/hung test under a temporary test-owned
        # subreaper. A shell that forks sleep leaves adopted children even if
        # every original output assertion passes. Reap only our direct children.
        import ctypes
        import signal
        children = Path(f"/proc/self/task/{os.getpid()}/children")
        self.assertEqual(children.read_text().split(), [])
        libc = ctypes.CDLL(None, use_errno=True)
        previous = ctypes.c_int()
        self.assertEqual(libc.prctl(37, ctypes.byref(previous), 0, 0, 0), 0)
        case, failures = None, []
        try:
            try:
                self.assertEqual(libc.prctl(36, 1, 0, 0, 0), 0)
                case = AccTests("test_a_missing_or_hung_tool_is_a_word_not_a_traceback")
                case.test_a_missing_or_hung_tool_is_a_word_not_a_traceback()
                adopted = [int(pid) for pid in children.read_text().split()]
                facts = [{"pid": pid, "comm": Path(f"/proc/{pid}/comm").read_text().strip()}
                         for pid in adopted]
                print("HUNG_FIXTURE_ADOPTED " + json.dumps(facts), flush=True)
                self.assertEqual(adopted, [], facts)
            except BaseException as error:
                failures.append(error)
            finally:
                if case is not None:
                    try:
                        self.assertIsNot(case.doCleanups(), False, "nested case cleanups failed")
                    except BaseException as error:
                        failures.append(error)
                # Empty inventory was asserted before this serial subreaper.
                # Retry finite failures, finish other exact owned children, and
                # retain every unexpected error even after successful draining.
                while True:
                    try:
                        owned = [int(pid) for pid in children.read_text().split()]
                    except (Exception, KeyboardInterrupt) as error:
                        failures.append(error)
                        continue
                    if not owned:
                        break
                    for pid in owned:
                        try:
                            done, _ = os.waitpid(pid, os.WNOHANG)
                            if not done:
                                try:
                                    os.kill(pid, signal.SIGKILL)
                                except ProcessLookupError:
                                    pass  # exit race; wait/reinventory still required
                                os.waitpid(pid, 0)
                        except ChildProcessError:
                            pass  # already reaped; next inventory must confirm absence
                        except (Exception, KeyboardInterrupt) as error:
                            failures.append(error)
        finally:
            # Independent of case construction, assertion, facts and draining.
            try:
                self.assertEqual(libc.prctl(36, previous.value, 0, 0, 0), 0)
            except BaseException as error:
                failures.append(error)
        if len(failures) == 1:
            raise failures[0]
        if failures:
            raise BaseExceptionGroup("fixture and owned cleanup failures", failures)

    # 1. Read-only subcommands issue no write.
    def test_read_only_subcommands_issue_no_write(self):
        with World(two_phones()) as w:
            w.record(X, live=True)
            w.fake("start", X)
            w.update(lambda d: d["journal"].append("2026-11-18T10:00:00+0700 h lantern[1]: "
                                                   "INFO notification access granted serial=x"))
            for args in (["record-pc"], ["record", X], ["record", M], ["mark", "m"]):
                self.assertIn(w.acc(*args)[0], (0, 1))
            w.clear_calls()
            for args in (["show", X], ["phones"], ["flags"], ["env"], ["attached", X],
                         ["released", X, M], ["wait-released", M, "--secs", "0"], ["down"],
                         ["wait-down", M, "--secs", "0"], ["settle", X, "ready"], ["zen", X],
                         ["same3", M], ["same3", X], ["heal-check", X], ["listeners", X],
                         ["post", X], ["pid", X], ["unit"], ["pins", X], ["journal", "access"],
                         ["journal", "user10", "--since-mark", "m"], ["journal", "click"],
                         ["journal", "errors"], ["journal", "pin"], ["saved-pins", X, M],
                         ["choices"], ["toml"]):
                w.acc(*args)
            calls = w.calls()
            self.assertGreater(len(calls), 30)
            self.assertEqual(writes(calls), [])
            # every command sent to a phone went through `adb -s <serial> shell <one argument>`
            for c in calls:
                if c["tool"] == "adb" and "shell" in c["argv"]:
                    self.assertEqual(len(c["argv"]), 4, c)

    def test_wait_boot_issues_no_write(self):
        with World() as w:
            w.update(lambda d: d["phones"][X].update(reboot_polls=1))
            rc, out = w.acc("wait-boot", X, "--secs", "5")
            self.assertEqual(rc, 0, out)
            self.assertIn("BOOTED", out)
            self.assertEqual(writes(w.calls()), [])

    # 2. One argument for the phone's shell, read back whole.
    def test_a_value_reaches_the_phones_shell_as_one_argument_and_is_read_back(self):
        his = f"{GBOARD};-921088104;77:{SWIFT};1 2:odd 'q' \"dq\"/.K;$HOME;`x`"
        with World({X: phone_state(enabled=his)}) as w:
            w.acc("record-pc")
            self.assertEqual(w.acc("record", X)[0], 0)
            w.update(lambda d: d["phones"][X]["settings"].update(
                {"secure/enabled_input_methods": "other.k/.K"}))
            w.clear_calls()
            rc, out = w.acc("put-back", X)
            self.assertEqual(rc, 0, out)
            puts = [c["argv"] for c in w.calls() if c["tool"] == "phone:settings"
                    and c["argv"][:1] == ["put"]]
            self.assertEqual(puts, [["put", "secure", "enabled_input_methods", his]])
            self.assertEqual(w.phone(X)["settings"]["secure/enabled_input_methods"], his)
            self.assertIn("OK: 20e9318 enabled_input_methods reads back his value", out)
            # adb itself got the whole command line as one argument after `shell`
            adb_put = [c["argv"] for c in w.calls() if c["tool"] == "adb"
                       and "settings put" in " ".join(c["argv"])]
            self.assertEqual(len(adb_put), 1)
            self.assertEqual(adb_put[0][:3], ["-s", X, "shell"])
            self.assertEqual(len(adb_put[0]), 4)

    def test_a_write_that_reads_back_different_is_a_mismatch(self):
        with World() as w:
            w.acc("record-pc")
            w.acc("record", X)
            w.update(lambda d: (d["phones"][X]["settings"].update(
                {"global/stay_on_while_plugged_in": "3"}), d.update(mangle_put=True)))
            rc, out = w.acc("put-back", X)
            self.assertEqual(rc, 1)
            self.assertIn("MISMATCH: 20e9318 stay_on_while_plugged_in", out)
            self.assertNotIn("OK:", out)

    def test_an_absent_value_is_deleted_and_read_back_as_null(self):
        with World({X: phone_state(stay="null")}) as w:
            w.acc("record-pc")
            w.acc("record", X)
            w.update(lambda d: d["phones"][X]["settings"].update(
                {"global/stay_on_while_plugged_in": "7"}))
            w.clear_calls()
            rc, out = w.acc("put-back", X)
            self.assertEqual(rc, 0, out)
            self.assertIn(["delete", "global", "stay_on_while_plugged_in"],
                          [c["argv"] for c in w.calls() if c["tool"] == "phone:settings"])
            self.assertIn("OK: 20e9318 stay_on_while_plugged_in", out)

    # 3. No write while a session is live; the guard is checked right before each write.
    def test_no_write_while_a_session_is_live(self):
        with World() as w:
            w.acc("record-pc")
            w.acc("record", X)
            w.acc("connect", X)
            w.clear_calls()
            rc, out = w.acc("put-back", X)
            self.assertEqual(rc, 2)
            self.assertIn("REFUSED", out)
            self.assertEqual(writes(w.calls()), [])

    def test_no_write_while_lanternd_starts_a_session_there(self):
        with World() as w:
            w.acc("record-pc")
            w.acc("record", X)
            w.update(lambda d: d["phones"][X]["settings"].update(
                {"global/stay_on_while_plugged_in": "3"}))
            real = acc.status
            with mock.patch.object(acc, "status", lambda: (
                    {X: {"serial": X, "state": "starting"}}, None)):
                rc, out = w.acc("put-back", X)
            self.assertEqual(rc, 2, out)
            self.assertIn("lanternd lists 20e9318 starting", out)
            self.assertEqual(writes(w.calls()), [])
            self.assertIs(acc.status, real)

    def test_the_guard_is_checked_again_right_before_each_write(self):
        with World() as w:
            w.acc("record-pc")
            w.acc("record", X)
            # two settings differ; a session appears on the phone right after the first write
            w.update(lambda d: (d["phones"][X]["settings"].update(
                {"secure/enabled_input_methods": "other.k/.K",
                 "global/stay_on_while_plugged_in": "3"}), d.update(session_after_write=True)))
            w.clear_calls()
            rc, out = w.acc("put-back", X)
            self.assertEqual(rc, 2, out)
            self.assertEqual(len(writes(w.calls())), 1, out)
            self.assertIn("REFUSED", out)
            self.assertEqual(w.phone(X)["settings"]["global/stay_on_while_plugged_in"], "3")

    # 4. The restore target is his value, never Lantern's.
    def test_the_leftover_lantern_keyboard_is_never_a_restore_target(self):
        with World({M: phone_state(default=IME,
                                   enabled=f"{GBOARD};1:{IME}:{SWIFT}")}) as w:
            w.acc("record-pc")
            rc, out = w.acc("record", M)
            self.assertEqual(rc, 0, out)
            self.assertIn("leftover Lantern keyboard: yes", out)
            his = json.loads((w.dir / f"{M}.json").read_text())["settings"]
            self.assertEqual(his["enabled_input_methods"], f"{GBOARD};1:{SWIFT}")
            self.assertEqual(his["default_input_method"], GBOARD)
            w.clear_calls()
            rc, out = w.acc("put-back", M)
            self.assertEqual(rc, 0, out)
            sent = " ".join(" ".join(c["argv"]) for c in writes(w.calls()))
            self.assertIn(f"ime disable {IME}", " ".join(" ".join(c["argv"]) for c in w.calls()
                                                         if c["tool"] == "adb"))
            self.assertNotIn(IME, sent.replace(f"disable {IME}", ""))
            self.assertEqual(w.acc("same3", M)[0], 0)

    def test_with_a_session_live_the_journals_originals_are_recorded(self):
        with World() as w:
            w.record(X, live=True)
            w.fake("start", X)  # live values are now Lantern's (7, its keyboard)
            w.acc("record-pc")
            rc, out = w.acc("record", X)
            self.assertEqual(rc, 0, out)
            his = json.loads((w.dir / f"{X}.json").read_text())
            self.assertEqual(his["choice"], "live")
            self.assertEqual(his["settings"], {
                "stay_on_while_plugged_in": "0", "default_input_method": GBOARD,
                "enabled_input_methods": f"{GBOARD};-921088104;77:{SWIFT}"})
            self.assertIn("the session journal's originals", out)

    def test_a_record_holding_lanterns_keyboard_is_refused(self):
        with World() as w:
            w.acc("record-pc")
            w.acc("record", X)
            f = w.dir / f"{X}.json"
            d = json.loads(f.read_text())
            d["settings"]["default_input_method"] = IME
            f.write_text(json.dumps(d))
            w.update(lambda d: d["phones"][X]["settings"].update(
                {"secure/default_input_method": SWIFT}))
            w.clear_calls()
            rc, out = w.acc("put-back", X)
            self.assertEqual(rc, 2)
            self.assertIn("holds the Lantern keyboard", out)
            self.assertEqual(writes(w.calls()), [])

    # 5. Per-phone choice.
    def restore(self, w):
        """Steps 9b-9i of the sheet: restore-flags, Quit (Sahaj), wait-down, start, reconnect,
        choices. Returns (choices rc, choices output, every vector of the restore)."""
        w.clear_calls()
        out = [w.acc("restore-flags")[1]]
        w.quit()
        out.append(w.acc("wait-down", X, M, "--secs", "1")[1])
        out.append(w.acc("run", "--", "systemctl", "--user", "start", "lanternd")[1])
        out.append(w.acc("reconnect", "--secs", "1")[1])
        rc, text = w.acc("choices")
        return rc, "".join(out) + text, w.calls()

    def step1(self, w, x_choice, m_choice):
        """Puts each phone in a step 1 state, then records."""
        for s, c in ((X, x_choice), (M, m_choice)):
            if c == "live":
                w.record(s, live=True, off=False)
                if w.load()["up"]:  # a stopped lanternd keeps `live` and runs no session
                    w.fake("start", s)
            elif c == "off":
                w.record(s, off=True)
            elif c == "unplugged":
                w.record(s, off=False)
                w.update(lambda d, s=s: d["phones"][s].update(attached=False))
        self.assertEqual(w.acc("record-pc")[0], 0)
        for s in (X, M):
            w.acc("record", s)
            self.assertEqual(json.loads((w.dir / f"{s}.json").read_text())["choice"],
                             {X: x_choice, M: m_choice}[s])

    def test_every_step_1_choice_ends_as_found(self):
        states = ("live", "waiting", "off", "unplugged")
        for xc in states:
            for mc in ("live", "waiting", "off"):
                with self.subTest(xiaomi=xc, motorola=mc), World(two_phones()) as w:
                    self.step1(w, xc, mc)
                    # the session: both phones connected, the Xiaomi's cable back in
                    w.update(lambda d: d["phones"][X].update(attached=True))
                    w.acc("connect", X)
                    w.acc("connect", M)
                    if xc == "unplugged":
                        w.update(lambda d: d["phones"][X].update(attached=False))
                    rc, out, calls = self.restore(w)
                    self.assertEqual(rc, 0, out)
                    self.assertEqual(out.count("AS FOUND"), 2, out)
                    connected = [c["argv"][1] for c in calls if c["tool"] == "lantern"
                                 and c["argv"][:1] == ["connect"]]
                    live = {s for s, c in ((X, xc), (M, mc)) if c == "live"}
                    self.assertLessEqual(set(connected), live, out)

    def test_a_waiting_phone_left_switched_off_stays_off_with_the_action_back(self):
        with World(two_phones()) as w:
            self.step1(w, "waiting", "live")
            w.acc("disconnect", X)  # e.g. a cut item left it switched off
            rc, out, calls = self.restore(w)
            self.assertEqual(rc, 1, out)
            self.assertIn("LEFT OFF", out)
            self.assertIn("LESS CONNECTED", out)
            # the one action, printed by restore-flags (9b) and again by choices (9i)
            self.assertEqual(out.count(f"lantern connect {X}`"), 2, out)
            self.assertNotIn(["connect", X], [c["argv"] for c in calls if c["tool"] == "lantern"])
            self.assertEqual(w.flags(X), {"off": True, "live": False})
            self.assertIn(f"{M}: AS FOUND", out)

    def test_the_tray_fallback_disconnects_a_waiting_phone_before_the_stop(self):
        with World(two_phones()) as w:
            self.step1(w, "waiting", "live")
            w.acc("connect", X)  # the Xiaomi has `live` now: a stop would keep it
            w.clear_calls()
            rc, out = w.acc("prepare-stop")
            self.assertEqual(rc, 0, out)
            self.assertIn(f"{X}: DISCONNECTED", out)
            self.assertIn("LESS CONNECTED", out)
            w.acc("run", "--", "systemctl", "--user", "stop", "lanternd")
            self.assertEqual(w.acc("wait-down", X, M, "--secs", "1")[0], 0)
            w.acc("run", "--", "systemctl", "--user", "start", "lanternd")
            w.acc("reconnect", "--secs", "1")
            rc, out = w.acc("choices")
            self.assertEqual(rc, 1, out)
            self.assertIn(f"{M}: AS FOUND", out)
            self.assertIn(f"{X}: DIFFERENT", out)
            self.assertNotIn(["connect", X], [c["argv"] for c in w.calls()
                                              if c["tool"] == "lantern"])

    def test_lanternd_not_running_at_step_1_ends_stopped_with_the_flags_as_found(self):
        with World(two_phones(), up=False) as w:
            self.step1(w, "live", "waiting")
            w.acc("run", "--", "systemctl", "--user", "start", "lanternd")
            w.acc("connect", M)
            w.acc("connect", X)
            rc, out, calls = self.restore(w)  # restore-flags ... reconnect: X live again
            w.acc("run", "--", "systemctl", "--user", "stop", "lanternd")
            rc, out = w.acc("choices")
            self.assertEqual(rc, 0, out)
            self.assertEqual(out.count("AS FOUND"), 2, out)
            self.assertEqual(w.acc("unit")[0], 0)

    # 6. Result words for both outcomes; an unreadable fact is the bad one.
    def test_checks_print_a_word_for_both_outcomes_and_unknown_when_unreadable(self):
        with World() as w:
            w.acc("record-pc")
            w.acc("record", X)
            good = {("same3", X): "SAME", ("zen", X): "DND OFF", ("released", X): "RELEASED",
                    ("attached", X): "ATTACHED", ("post", X): "SAME", ("env",): "NO LANTERN_",
                    ("listeners", X): "SAME WITHOUT COMPANION", ("unit",): "SAME",
                    ("toml",): "SAME", ("choices",): "AS FOUND", ("pins", X): "FAVOURITES",
                    ("journal", "user10"): "NO USER10 LINE", ("phones",): f"{X} waiting"}
            for args, word in good.items():
                rc, out = w.acc(*args)
                self.assertIn(word, out, args)
                if word not in ("FAVOURITES", "NO USER10 LINE"):
                    self.assertEqual(rc, 0, (args, out))
                else:
                    self.assertNotEqual(rc, 0, (args, out))
            # the bad outcome of each
            w.update(lambda d: (d["phones"][X]["settings"].update(
                {"global/zen_mode": "1", "global/stay_on_while_plugged_in": "3"}),
                d["phones"][X].update(post="granted", listeners="x/.Y"),
                d["env"].update(LANTERN_SERIAL=X), d.update(enabled="disabled")))
            bad = {("same3", X): "DIFFERENT", ("zen", X): "DND ON", ("post", X): "DIFFERENT",
                   ("listeners", X): "DIFFERENT", ("env",): "SET: LANTERN_SERIAL",
                   ("unit",): "DIFFERENT", ("attached", M): "NOT ATTACHED"}
            for args, word in bad.items():
                rc, out = w.acc(*args)
                self.assertIn(word, out, args)
                self.assertNotEqual(rc, 0, (args, out))
            w.fake("start", X)
            rc, out = w.acc("released", X)
            self.assertEqual((rc, out.split()[1:3]), (1, ["NOT", "RELEASED"]))
            # adb failing, or answering with nothing at all, is never a pass
            for broken in ({"adb_broken": True}, {"shell_silent": True}):
                w.update(lambda d: (d.pop("adb_broken", None), d.pop("shell_silent", None),
                                    d.update(broken)))
                for args in (("same3", X), ("zen", X), ("released", X), ("post", X),
                             ("listeners", X), ("pid", X), ("heal-check", X)):
                    rc, out = w.acc(*args)
                    self.assertNotEqual(rc, 0, (broken, args, out))
                    self.assertTrue(re.search(r"UNKNOWN|REFUSED", out), (broken, args, out))
            w.update(lambda d: (d.pop("adb_broken", None), d.pop("shell_silent", None),
                                d.update(status_garbage=True)))
            self.assertEqual(w.acc("phones")[0], 1)
            rc, out = w.acc("choices")
            self.assertEqual(rc, 2)
            self.assertIn("UNKNOWN", out)

    def test_a_settle_that_never_arrives_says_so(self):
        with World() as w:
            rc, out = w.acc("settle", X, "ready", "--secs", "0.05")
            self.assertEqual(rc, 1)
            self.assertIn("NOT SETTLED", out)
            self.assertIn("reads waiting", out)

    # 7. Step 1's records are never overwritten.
    def test_re_running_step_1_refuses_and_overwrites_nothing(self):
        with World() as w:
            self.assertEqual(w.acc("record-pc")[0], 0)
            self.assertEqual(w.acc("record", X)[0], 0)
            before = {f.name: f.read_bytes() for f in w.dir.iterdir()}
            w.update(lambda d: d["phones"][X]["settings"].update(
                {"global/stay_on_while_plugged_in": "7"}))
            rc, out = w.acc("record-pc")
            self.assertEqual(rc, 2)
            self.assertIn("REFUSED", out)
            rc, out = w.acc("record", X)
            self.assertEqual(rc, 2)
            self.assertIn("REFUSED", out)
            self.assertEqual({f.name: f.read_bytes() for f in w.dir.iterdir()}, before)

    def test_an_unplugged_phone_keeps_its_choice_when_its_values_are_added(self):
        with World(two_phones()) as w:
            w.record(M, off=True)
            w.update(lambda d: d["phones"][M].update(attached=False))
            w.acc("record-pc")
            rc, out = w.acc("record", M)
            self.assertIn("no phone values recorded yet", out)
            self.assertEqual(w.acc("record", M)[0], 1)  # still not plugged in
            w.update(lambda d: d["phones"][M].update(attached=True))
            rc, out = w.acc("record", M)
            self.assertEqual(rc, 0, out)
            d = json.loads((w.dir / f"{M}.json").read_text())
            self.assertEqual((d["choice"], d["flags"]["off"]), ("unplugged", True))
            self.assertIn("settings", d)
            self.assertEqual(w.acc("record", M)[0], 2)

    # 8. Privacy.
    def test_no_title_text_or_other_apps_package_is_printed_or_stored(self):
        secret = "Lantern test private-title-text"
        lines = [
            "2026-11-18T10:00:01+0700 h lantern[1]: \x1b[32mINFO\x1b[0m lantern::notifs: phone "
            "notification shown serial=\"ZD222LMDFV\" pkg=\"org.example.work\" user=10 id=4 "
            f"replaces=0 {secret}",
            "2026-11-18T10:00:02+0700 h lantern[1]: INFO phone notification shown "
            "serial=\"20e9318\" pkg=\"org.example.home\" user=0 id=5",
            "2026-11-18T10:00:03+0700 h lantern[1]: INFO phone notification clicked "
            "serial=\"20e9318\" pkg=\"org.example.home\" user=0 token=true",
            "2026-11-18T10:00:04+0700 h lantern[1]: INFO phone notification clicked "
            "serial=\"20e9318\" pkg=\"dev.lantern.companion\" user=0 token=false",
            "2026-11-18T10:00:05+0700 h lantern[1]: INFO notification access granted "
            f"serial=\"20e9318\" {secret}",
        ]
        with World() as w:
            w.update(lambda d: d.update(journal=lines))
            w.acc("record-pc")
            rc, rec_out = w.acc("record", X)
            outs = [rec_out]
            for kind in ("user10", "click", "access"):
                rc, out = w.acc("journal", kind)
                self.assertEqual(rc, 0, out)
                outs.append(out)
            user10 = outs[1].splitlines()[1:]
            self.assertEqual(user10, ["  2026-11-18T10:00:01+0700"])
            self.assertIn("token=true pkg=another app", outs[2])
            self.assertIn("token=false pkg=the companion", outs[2])
            everything = "".join(outs) + "".join(
                f.read_text(errors="replace") for f in w.dir.iterdir() if f.suffix != ".tgz")
            for word in ("org.example", "private-title-text"):
                self.assertNotIn(word, everything)
            self.assertIn(PRIVATE_LISTENER, (w.dir / f"{X}.json").read_text())
            # the listener list is stored for the restore check but never printed
            self.assertNotIn(PRIVATE_LISTENER, "".join(outs))

    def test_journal_errors_prints_lanterns_own_warnings_with_every_app_name_masked(self):  # A9
        lines = [
            "2026-11-18T10:00:01+0700 h lantern[1]: \x1b[31mERROR\x1b[0m lantern::daemon: failed "
            "to start adb track-devices: No such file",
            "2026-11-18T10:00:02+0700 h lantern[1]: WARN lantern::window: open of "
            "org.example.work.Main failed user=10 pkg=\"org.example.work\"",
            "2026-11-18T10:00:03+0700 h lantern[1]: INFO lantern::notifs: phone notification "
            "shown serial=\"ZD222LMDFV\" pkg=\"org.example.home\" user=10 id=4",
            "2026-11-18T10:00:04+0700 h lantern[1]: WARN lantern::companion: "
            "dev.lantern.companion unavailable title=\"private-title-text\"",
            "2026-11-18T10:00:05+0700 h lantern[1]: WARN lantern::daemon: helper error "
            "error=open com.twoseg failed: no launchable activity",
        ]
        with World() as w:
            w.update(lambda d: d.update(journal=lines))
            w.acc("record-pc")
            rc, out = w.acc("journal", "errors")
            self.assertEqual(rc, 0, out)
            self.assertIn("FOUND 4 errors line(s)", out)
            self.assertIn("ERROR lantern::daemon: failed to start adb track-devices", out)
            self.assertIn("dev.lantern.companion unavailable", out)
            for word in ("org.example", "com.twoseg", "private-title-text", "user=10",
                         "phone notification"):
                self.assertNotIn(word, out)
            w.update(lambda d: d.update(journal=lines[2:3]))
            rc, out = w.acc("journal", "errors")
            self.assertEqual((rc, "NO ERRORS LINE" in out), (1, True), out)

    # Fix round 4 (task-7-review-r2 A1-A13).
    def assert_nothing_recorded(self, w, s, rc, out):
        self.assertEqual(rc, 2, out)
        self.assertFalse((w.dir / f"{s}.json").exists(), out)

    def test_record_refuses_a_phone_lanternd_starts_a_session_on(self):  # A1
        for state in ("starting", "retrying", "reconnecting", "undoing"):
            with self.subTest(state=state), World() as w:
                w.update(lambda d: d.update(status_override={X: state}))
                w.acc("record-pc")
                w.clear_calls()
                rc, out = w.acc("record", X)
                self.assertIn("NOT RELEASED", out)
                self.assertIn(state, out)
                self.assert_nothing_recorded(w, X, rc, out)
                self.assertEqual(writes(w.calls()), [])

    def test_record_refuses_when_lanternd_and_the_phone_disagree(self):  # A1
        # ready with no helper or journal on the phone; waiting with a helper running
        for override, session in (("ready", False), ("waiting", True)):
            with self.subTest(lanternd=override, helper=session), World() as w:
                if session:
                    w.record(X, live=True)
                    w.fake("start", X)
                w.update(lambda d: d.update(status_override={X: override}))
                w.acc("record-pc")
                rc, out = w.acc("record", X)
                self.assertIn("NOT RELEASED", out)
                self.assert_nothing_recorded(w, X, rc, out)

    def test_record_discards_its_reads_when_a_session_comes_up_meanwhile(self):  # A1
        with World() as w:
            # lanternd lists the phone waiting at the first check; the session (its helper
            # journals, then writes stay-awake 7 and its keyboard) comes up during the reads
            w.update(lambda d: d.update(start_on_read=X))
            w.acc("record-pc")
            rc, out = w.acc("record", X)
            self.assertTrue(w.phone(X)["session"], "the fake session did not come up")
            self.assertIn("NOT RELEASED", out)
            self.assert_nothing_recorded(w, X, rc, out)
            # once it has settled, a new run records his values from the journal
            rc, out = w.acc("record", X)
            self.assertEqual(rc, 0, out)
            his = json.loads((w.dir / f"{X}.json").read_text())["settings"]
            self.assertEqual(his["stay_on_while_plugged_in"], "0")
            self.assertEqual(his["default_input_method"], GBOARD)

    def test_a_dead_sessions_journal_without_a_helper_still_gives_the_originals(self):  # A1
        with World() as w:
            w.record(X, live=True)
            w.fake("start", X)
            w.update(lambda d: d["phones"][X].update(session=False))  # helper gone, journal left
            w.record(X, live=False)
            w.acc("record-pc")
            rc, out = w.acc("record", X)
            self.assertEqual(rc, 0, out)
            his = json.loads((w.dir / f"{X}.json").read_text())
            self.assertEqual(his["settings"]["stay_on_while_plugged_in"], "0")
            self.assertEqual(his["choice"], "waiting")

    def test_a_phone_off_adb_but_reconnecting_is_unknown_not_unplugged(self):  # A13
        with World(two_phones()) as w:
            w.record(X, live=True)
            w.update(lambda d: (d["phones"][X].update(attached=False),
                                d.update(status_override={X: "reconnecting"})))
            w.acc("record-pc")
            rc, out = w.acc("record", X)
            self.assertIn("UNKNOWN", out)
            self.assertIn("run this again in 15 s", out)
            self.assert_nothing_recorded(w, X, rc, out)

    def test_write_guard_refuses_an_unreadable_status(self):  # A2 (P3b)
        with World() as w:
            w.acc("record-pc")
            w.acc("record", X)
            w.update(lambda d: (d["phones"][X]["settings"].update(
                {"global/stay_on_while_plugged_in": "3"}), d.update(status_garbage=True)))
            w.clear_calls()
            rc, out = w.acc("put-back", X)
            self.assertEqual(rc, 2, out)
            self.assertIn("REFUSED: cannot tell whether lanternd serves", out)
            self.assertEqual(writes(w.calls()), [])

    def test_write_guard_refuses_a_journal_left_without_a_helper(self):  # A2 (P3d)
        with World() as w:
            w.acc("record-pc")
            w.acc("record", X)
            w.update(lambda d: (d["phones"][X]["settings"].update(
                {"global/stay_on_while_plugged_in": "3"}),
                d["phones"][X].update(journal={"v": 2, "entries": []})))
            w.clear_calls()
            rc, out = w.acc("put-back", X)
            self.assertEqual(rc, 2, out)
            self.assertIn("NOT RELEASED", out)
            self.assertEqual(writes(w.calls()), [])

    def test_same3_does_not_compare_while_a_session_is_live(self):  # A2 (P3e)
        with World() as w:
            w.acc("record-pc")
            w.acc("record", X)
            w.acc("connect", X)
            rc, out = w.acc("same3", X)
            self.assertEqual(rc, 2, out)
            self.assertIn("NOT COMPARED", out)
            self.assertNotIn("SAME:", out)

    def test_a_journal_orig_null_is_recorded_as_absent_not_as_the_live_value(self):  # A2 (P4e)
        with World({X: phone_state(stay="null")}) as w:
            w.record(X, live=True)
            w.fake("start", X)  # live stay-awake is now 7; its journal orig is null
            w.acc("record-pc")
            rc, out = w.acc("record", X)
            self.assertEqual(rc, 0, out)
            his = json.loads((w.dir / f"{X}.json").read_text())["settings"]
            self.assertEqual(his["stay_on_while_plugged_in"], "null")

    def test_reconnect_disconnects_a_phone_that_connected_by_itself(self):  # A2 (P5a), A4
        with World(two_phones()) as w:
            self.step1(w, "waiting", "live")
            w.record(X, live=True, off=False)
            w.fake("start", X)  # a phone step 1 found waiting connects by itself
            w.clear_calls()
            rc, out = w.acc("reconnect", "--secs", "0.05")
            self.assertEqual(rc, 1, out)
            self.assertIn(["disconnect", X], [c["argv"] for c in w.calls()
                                              if c["tool"] == "lantern"])
            self.assertIn(f"{X}: DISCONNECTED", out)
            self.assertEqual(w.flags(X), {"off": True, "live": False})
            self.assertFalse(w.phone(X)["session"])

    def test_reconnect_says_not_disconnected_when_the_disconnect_did_not_land(self):  # A4
        with World(two_phones()) as w:
            self.step1(w, "waiting", "live")
            w.record(X, live=True, off=False)
            w.fake("start", X)
            w.update(lambda d: d.update(disconnect_broken=True))
            rc, out = w.acc("reconnect", "--secs", "0.05")
            self.assertEqual(rc, 1, out)
            self.assertIn(f"{X}: NOT DISCONNECTED", out)
            self.assertNotIn(f"{X}: DISCONNECTED", out)

    def test_choices_compares_lanternds_state_too(self):  # A2 (P5b)
        with World(two_phones()) as w:
            self.step1(w, "live", "waiting")
            w.fake("end", X)  # flags still live, but no session: lanternd lists it waiting
            rc, out = w.acc("choices")
            self.assertEqual(rc, 1, out)
            self.assertIn(f"{X}: DIFFERENT: step 1 live; now waiting", out)

    def test_choices_wants_a_step_1_phone_attached(self):  # A2 (P5c)
        with World(two_phones(), up=False) as w:
            self.step1(w, "live", "waiting")  # lanternd down: flags only
            w.update(lambda d: d["phones"][X].update(attached=False))
            rc, out = w.acc("choices")
            self.assertEqual(rc, 1, out)
            self.assertIn(f"{X}: DIFFERENT", out)
            self.assertIn("not attached", out)

    def test_prepare_stop_leaves_a_step_1_live_phone_alone(self):  # A2 (P5e)
        with World(two_phones()) as w:
            self.step1(w, "live", "waiting")
            w.clear_calls()
            rc, out = w.acc("prepare-stop")
            self.assertEqual(rc, 0, out)
            self.assertNotIn(["disconnect", X], [c["argv"] for c in w.calls()
                                                 if c["tool"] == "lantern"])
            self.assertIn(f"{X}: NOTHING TO DO", out)

    def test_lanternd_pids_reads_proc_and_fails_closed_on_an_unreadable_process(self):  # A2
        root = Path(tempfile.mkdtemp(prefix="acc-proc-"))
        try:
            def proc(pid, uid, argv):
                d = root / str(pid)
                d.mkdir()
                (d / "status").write_text(f"Name:\tx\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n")
                (d / "cmdline").write_bytes(b"\0".join(a.encode() for a in argv) + b"\0")
            me = os.getuid()
            proc(100, me, ["/home/u/.local/bin/lantern", "daemon"])
            proc(101, me + 1, ["/home/v/.local/bin/lantern", "daemon"])
            proc(102, me, ["/home/u/.local/bin/lantern", "open", "x"])
            proc(103, me, ["lantern", "daemon"])
            (root / "self").mkdir()
            (root / "104").mkdir()  # vanished: no status file any more
            with mock.patch.object(acc, "PROC", root):
                self.assertEqual(acc.lanternd_pids(), [100, 103])
                (root / "105").mkdir()
                (root / "105" / "status").mkdir()  # can't be read, and not because it exited
                with self.assertRaises(acc.Unknown):
                    acc.lanternd_pids()
                # an unreadable process never reads as "lanternd not running"
                with mock.patch.object(acc, "run", lambda *a, **k: (
                        1, "", "Error: lanternd is not running (cannot connect)")):
                    phones, why = acc.status()
                    self.assertIsNone(phones)
                    self.assertNotEqual(why, acc.NOT_RUNNING)
                    self.assertNotEqual(acc.down()[0], "DOWN")
        finally:
            shutil.rmtree(root, ignore_errors=True)

    def test_failures_print_a_word_not_a_traceback(self):  # A5
        with World() as w:
            rc, out = w.acc("choices")  # no unit.txt yet
            self.assertEqual(rc, 2, out)
            self.assertIn("REFUSED", out)
            w.acc("record-pc")
            w.acc("record", X)
            rc, out = w.acc("journal", "access", "--since-mark", "never-marked")
            self.assertEqual(rc, 2, out)
            self.assertIn("REFUSED", out)
            (w.dir / "before.tgz").write_bytes(b"not a tar file")
            rc, out = w.acc("toml")
            self.assertEqual(rc, 2, out)
            self.assertIn("UNKNOWN", out)
            (w.dir / f"{X}.json").write_text("{not json")
            for args in (["choices"], ["restore-flags"], ["show", X], ["same3", X]):
                rc, out = w.acc(*args)
                self.assertEqual(rc, 2, (args, out))
                self.assertIn(f"UNKNOWN: {X}.json in {w.dir} can't be read", out, args)
            # anything unforeseen still ends in a word, naming no value
            with mock.patch.object(acc, "cmd_phones", side_effect=RuntimeError("kbd.g/.G")):
                rc, out = w.acc("phones")
            self.assertEqual(rc, 2, out)
            self.assertIn("UNKNOWN", out)
            self.assertIn("RuntimeError", out)
            self.assertNotIn("kbd.g", out)

    def test_a_failed_record_pc_leaves_nothing_behind_so_it_can_be_redone(self):  # A5
        with World() as w:
            blocked = w.home / ".config/lantern"
            blocked.mkdir(parents=True)
            (blocked / "settings.toml").write_text("x = 1\n")
            (blocked / "settings.toml").chmod(0)
            try:
                rc, out = w.acc("record-pc")
                self.assertEqual(rc, 2, out)
                self.assertIn("UNKNOWN", out)
                self.assertEqual(sorted(p.name for p in w.dir.iterdir())
                                 if w.dir.exists() else [], [])
            finally:
                (blocked / "settings.toml").chmod(0o600)
            rc, out = w.acc("record-pc")
            self.assertEqual(rc, 0, out)
            self.assertIn("RECORDED", out)

    def test_record_show_and_same3_print_no_keyboard_id(self):  # A9
        with World({M: phone_state(default=IME, enabled=f"{GBOARD};1:{IME}:{SWIFT}")}) as w:
            w.acc("record-pc")
            outs = [w.acc("record", M)[1], w.acc("show", M)[1], w.acc("same3", M)[1]]
            w.update(lambda d: d["phones"][M]["settings"].update(
                {"secure/default_input_method": SWIFT}))
            rc, out = w.acc("same3", M)
            self.assertEqual(rc, 1, out)
            self.assertIn("default_input_method: differs", out)
            outs.append(out)
            w.update(lambda d: d.update(mangle_put=True))
            w.update(lambda d: d["phones"][M]["settings"].update(
                {"global/stay_on_while_plugged_in": "3"}))
            outs.append(w.acc("put-back", M)[1])
            text = "".join(outs)
            for word in ("kbd.", "LanternIme", "dev.lantern.companion/"):
                self.assertNotIn(word, text)
            self.assertIn(str(w.dir / f"{M}.json"), outs[0])
            self.assertIn("enabled_input_methods: 2 entries", outs[1])
            self.assertIn("leftover Lantern keyboard: yes", outs[1])

    def test_a_refused_first_record_pc_shows_the_old_backups_time(self):  # A10
        with World() as w:
            w.dir.mkdir(parents=True)
            (w.dir / "t0.txt").write_text("2026-11-01 09:30:00\n")
            rc, out = w.acc("record-pc")
            self.assertEqual(rc, 2, out)
            self.assertIn("REFUSED", out)
            self.assertIn("2026-11-01 09:30:00", out)
            self.assertIn("move the directory aside only with Sahaj's OK", out)
            self.assertEqual((w.dir / "t0.txt").read_text(), "2026-11-01 09:30:00\n")

    def test_a_stub_home_or_path_is_refused_first(self):  # A11
        import pwd
        real = pwd.getpwuid(os.getuid()).pw_dir
        ok_path = f"{real}/.local/bin:/usr/local/bin:/usr/bin:/bin"
        cases = {
            "home": ({"HOME": "/tmp/stub-home", "PATH": ok_path}, "HOME"),
            "scratch": ({"HOME": real, "PATH": f"{real}/x/cache/scratch/p6/bin:{ok_path}"},
                        "scratch/p6/bin"),
            "stub": ({"HOME": real, "PATH": f"/tmp/w/stubs:{ok_path}"}, "/tmp/w/stubs"),
            "fake": ({"HOME": real, "PATH": f"/tmp/w/fake-bin:{ok_path}"}, "/tmp/w/fake-bin"),
        }
        for name, (env, named) in cases.items():
            with self.subTest(name), mock.patch.dict(os.environ, env), \
                    mock.patch.object(acc, "run", side_effect=AssertionError("spawned")):
                problems = acc.env_problems()
                self.assertTrue(any(named in p for p in problems), problems)
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    rc = acc.main(["--dir", "/tmp/acc-env-test-not-created", "phones"])
                self.assertEqual(rc, 2)
                self.assertIn("BAD ENV", out.getvalue())
                self.assertIn(named, out.getvalue())
                self.assertFalse(Path("/tmp/acc-env-test-not-created").exists())
        # the same directories after the system ones, or none at all, are fine
        for path in (ok_path, f"{ok_path}:/tmp/w/stubs:{real}/x/cache/scratch/b"):
            with mock.patch.dict(os.environ, {"HOME": real, "PATH": path}):
                self.assertEqual(acc.env_problems(), [], path)

    # Plan 7: `saved-pins` (the wallet's item counts) and `journal pin`.
    ALIAS = "/org/freedesktop/secrets/collection/login"  # not the literal `kdewallet`
    ALIAS_VECTOR = ["--user", "--auto-start=no", "--json=short", "call", "org.freedesktop.secrets",
                    "/org/freedesktop/secrets", "org.freedesktop.Secret.Service", "ReadAlias", "s",
                    "default"]
    LOCKED_VECTOR = ["--user", "--auto-start=no", "--json=short", "get-property",
                     "org.freedesktop.secrets", ALIAS, "org.freedesktop.Secret.Collection",
                     "Locked"]

    @staticmethod
    def search_vector(serial):
        return ["--user", "--auto-start=no", "--json=short", "call", "org.freedesktop.secrets",
                "/org/freedesktop/secrets", "org.freedesktop.Secret.Service", "SearchItems",
                "a{ss}", "--", "2", "application", "lantern", "serial", serial]

    @staticmethod
    def item(n):
        return f"/org/freedesktop/secrets/collection/kdewallet/{n}"

    def busctl_calls(self, w):
        return [c["argv"] for c in w.calls() if c["tool"] == "busctl"]

    def test_saved_pins_reads_locked_first_then_counts_paths_only(self):  # T4
        with World(two_phones()) as w:
            w.update(lambda d: d.update(wallet={
                "locked": False,
                "items": {X: [self.item(11)], M: [self.item(12), self.item(13)]}}))
            rc, out = w.acc("saved-pins", "Q123", X, M)
            self.assertEqual(rc, 0, out)
            self.assertEqual(out.splitlines(), ["wallet: open", "Q123: 0 saved", f"{X}: 1 saved",
                                                f"{M}: 2 saved"])
            self.assertEqual(self.busctl_calls(w), [self.ALIAS_VECTOR, self.LOCKED_VECTOR,
                                                    self.search_vector("Q123"),
                                                    self.search_vector(X),
                                                    self.search_vector(M)])
            # nothing of what the service answered but the count: no path, no collection
            self.assertNotIn("/org/", out)
            self.assertNotIn("kdewallet", out)

    def test_saved_pins_counts_a_locked_item_too(self):  # T4
        with World() as w:
            w.update(lambda d: d.update(wallet={"items": {X: [self.item(1)]},
                                                "locked_items": {X: [self.item(2)]}}))
            rc, out = w.acc("saved-pins", X)
            self.assertEqual((rc, out.splitlines()), (0, ["wallet: open", f"{X}: 2 saved"]))

    def test_saved_pins_never_searches_a_locked_wallet(self):  # T4
        with World() as w:
            w.update(lambda d: d.update(wallet={"locked": True, "items": {X: [self.item(1)]}}))
            rc, out = w.acc("saved-pins", X, M)
            self.assertEqual(rc, 1, out)
            self.assertTrue(out.startswith("wallet: LOCKED"), out)
            self.assertNotIn(" saved", out)
            self.assertEqual(self.busctl_calls(w), [self.ALIAS_VECTOR, self.LOCKED_VECTOR])

    def test_saved_pins_unreadable_wallet_or_search_is_unknown(self):  # T4
        cases = {  # wallet world: (rc, the lines that must be printed, searches made)
            "property fails": ({"property_fails": True}, 2, ["wallet: UNKNOWN"], 0),
            "property garbage": ({"property_garbage": True}, 2, ["wallet: UNKNOWN"], 0),
            "search fails": ({"search_fails": [X], "items": {M: [self.item(5)]}}, 2,
                             ["wallet: open", f"{X}: UNKNOWN", f"{M}: 1 saved"], 2),
            "search garbage": ({"search_garbage": [X]}, 2,
                               ["wallet: open", f"{X}: UNKNOWN", f"{M}: 0 saved"], 2),
        }
        for name, (wallet, want_rc, lines, searches) in cases.items():
            with self.subTest(name), World(two_phones()) as w:
                w.update(lambda d: d.update(wallet=wallet))
                rc, out = w.acc("saved-pins", X, M)
                self.assertEqual(rc, want_rc, out)
                got = [l.split(" (")[0] for l in out.splitlines()]
                self.assertEqual(got, lines, out)
                self.assertEqual(sum("SearchItems" in c for c in self.busctl_calls(w)), searches)
                # no service text, no path, no traceback
                for bad in ("Access denied", "activatable", "/org/", "Traceback"):
                    self.assertNotIn(bad, out)

    def test_saved_pins_reads_nothing_secret_and_watches_nothing(self):  # T4
        with World() as w:
            w.update(lambda d: d.update(wallet={"items": {X: [self.item(1)]}}))
            w.acc("saved-pins", X)
            w.update(lambda d: d.update(wallet={"locked": True}))
            w.acc("saved-pins", X)
            calls = self.busctl_calls(w)
            self.assertEqual(len(calls), 5)
            for argv in calls:
                for word in ("GetSecret", "GetSecrets", "Unlock", "OpenSession", "monitor",
                             "BecomeMonitor", "capture", "Delete", "CreateItem", "set-property"):
                    self.assertNotIn(word, argv)
            self.assertEqual(writes(w.calls()), [])

    def test_saved_pins_refuses_a_serial_that_looks_like_an_option(self):  # T4
        with World() as w:
            rc, out = w.acc("saved-pins", "--", "-x")
            self.assertEqual(rc, 2, out)
            self.assertIn("REFUSED", out)
            self.assertEqual(self.busctl_calls(w), [])

    def test_saved_pins_resolves_the_default_alias_not_a_literal_path(self):  # fix1 R8/S6
        with World() as w:
            w.update(lambda d: d.update(wallet={"items": {X: [self.item(1)]}}))
            rc, out = w.acc("saved-pins", X)
            self.assertEqual((rc, out.splitlines()), (0, ["wallet: open", f"{X}: 1 saved"]))
            calls = self.busctl_calls(w)
            self.assertEqual(calls[:2], [self.ALIAS_VECTOR, self.LOCKED_VECTOR])
            for argv in calls:
                self.assertNotIn("/org/freedesktop/secrets/collection/kdewallet", argv)
        self.assertNotIn("collection/kdewallet", (HERE / "acc.py").read_text())

    def test_saved_pins_without_a_default_wallet_or_service_reads_nothing_more(self):  # fix1
        cases = {"no default wallet": ({"alias": "/"}, "wallet: UNKNOWN (no default wallet)", 1),
                 "no secret service": ({"no_service": True},
                                       "wallet: UNKNOWN (no secret service)", 1),
                 "alias garbage": ({"alias_garbage": True}, "wallet: UNKNOWN", 1)}
        for name, (wallet, line, calls) in cases.items():
            with self.subTest(name), World() as w:
                w.update(lambda d: d.update(wallet=wallet))
                rc, out = w.acc("saved-pins", X)
                self.assertEqual(rc, 2, out)
                self.assertTrue(out.startswith(line), out)
                self.assertEqual(len(self.busctl_calls(w)), calls)
                self.assertNotIn("/org/", out)

    def test_every_saved_pins_busctl_call_starts_nothing(self):  # fix1 S13
        with World() as w:
            w.acc("saved-pins", X, M)
            calls = self.busctl_calls(w)
            self.assertEqual(len(calls), 4)
            for argv in calls:
                self.assertEqual(argv[:2], ["--user", "--auto-start=no"], argv)

    def test_flags_shows_the_saved_pin_keys_of_each_record(self):  # T4
        with World(two_phones()) as w:
            w.record(X)
            w.record(M, off=True, remember_pin=True, pin_rejected=True)
            rc, out = w.acc("flags")
            self.assertEqual(rc, 0, out)
            self.assertIn(f"{X} off=False live=False notif_access=False remember_pin=False "
                          "pin_rejected=False", out)
            self.assertIn(f"{M} off=True live=False notif_access=False remember_pin=True "
                          "pin_rejected=True", out)

    PIN_JOURNAL = [
        '2026-11-23T10:00:01+0700 h lantern[1]:  INFO lantern::daemon: remember PIN switched in '
        'Lantern serial="ZD222LMDFV" on=true',
        '2026-11-23T10:00:05+0700 h lantern[1]:  INFO lantern::unlock: phone locked: asking for '
        'its PIN serial="ZD222LMDFV" reason=Clipboard',
        '2026-11-23T10:00:30+0700 h lantern[1]:  INFO lantern::daemon::ipc: unlock result '
        'serial="ZD222LMDFV" ok=true reason=""',
        '2026-11-23T10:00:31+0700 h lantern[1]:  WARN lantern::unlock: saved PIN: not stored '
        'serial="ZD222LMDFV" why=a wallet prompt is needed',
        '2026-11-23T10:00:40+0700 h lantern[1]:  INFO lantern::notifs: phone notification shown '
        'serial="ZD222LMDFV" pkg=com.example.secretchat user=10 title_len=9',
        '2026-11-23T10:01:00+0700 h lantern[1]:  INFO lantern::unlock: saved PIN: stored '
        'serial="ZD222LMDFV"',
        '2026-11-23T10:02:00+0700 h lantern[1]:  INFO lantern::unlock: saved PIN: handed to the '
        'session serial="ZD222LMDFV"',
    ]

    def test_journal_pin_prints_the_saved_pin_lines_and_whether_an_attempt_is_in_flight(self):
        with World() as w:  # T4
            w.record(M)
            w.update(lambda d: d.update(journal=self.PIN_JOURNAL))
            w.acc("record-pc")
            rc, out = w.acc("journal", "pin")
            self.assertEqual(rc, 0, out)
            self.assertIn("FOUND 5 pin line(s)", out)
            self.assertIn("ZD222LMDFV remember PIN switched in Lantern", out)
            self.assertIn("ZD222LMDFV unlock result ok=true", out)
            self.assertIn("ZD222LMDFV saved PIN: not stored why=a wallet prompt is needed", out)
            self.assertIn("ZD222LMDFV saved PIN: stored", out)
            self.assertIn("ZD222LMDFV: ATTEMPT IN FLIGHT", out)
            for bad in ("secretchat", "com.example", "user=10", "title"):
                self.assertNotIn(bad, out)
            w.update(lambda d: d["journal"].append(
                '2026-11-23T10:02:03+0700 h lantern[1]:  INFO lantern::daemon::ipc: unlock '
                'result serial="ZD222LMDFV" ok=false reason="lock screen not reached"'))
            rc, out = w.acc("journal", "pin")
            self.assertIn("ZD222LMDFV unlock result ok=false reason=lock screen not reached",
                          out)
            self.assertIn("ZD222LMDFV: NO ATTEMPT IN FLIGHT", out)
            w.update(lambda d: d.update(journal=self.PIN_JOURNAL[4:5]))
            rc, out = w.acc("journal", "pin")
            self.assertEqual(rc, 0, out)  # final F1: a verdict, no hit
            self.assertIn("FOUND 0 pin line(s)", out)
            self.assertIn(f"{M}: NO HAND-OFF SINCE THE MARK", out)

    # fix1 S2: every way an attempt ends ends `journal pin`'s in-flight verdict.
    @staticmethod
    def jl(message, target="lantern::unlock", level="INFO", t="10:00:01", proc="lantern[1]"):
        return f"2026-11-23T{t}+0700 h {proc}:  {level} {target}: {message}"

    HANDED = 'saved PIN: handed to the session serial="ZD222LMDFV"'
    SYSTEMD_START = ("2026-11-23T10:00:09+0700 h systemd[900]: Started lanternd.service - "
                     "Lantern phone daemon.")

    def verdict(self, lines, known=(M,)):
        with World(two_phones()) as w:
            for s in known:
                w.record(s)
            w.update(lambda d: d.update(journal=lines))
            w.acc("record-pc")
            rc, out = w.acc("journal", "pin")
            return rc, out

    def test_journal_pin_every_ending_ends_the_attempt(self):  # fix1 S2
        endings = {
            "its result": self.jl('unlock result serial="ZD222LMDFV" ok=false reason="wrong PIN"',
                                  "lantern::daemon::ipc"),
            "the expiry": self.jl('saved PIN: no unlock result in time serial="ZD222LMDFV"'),
            "not sent": self.jl('saved PIN: not used serial="ZD222LMDFV" why="not sent"'),
            "a new session": self.jl('saved PIN: a new session before its result '
                                     'serial="ZD222LMDFV"'),
            "lanternd stopping": self.jl('lanternd is stopping during a saved-PIN attempt; it is '
                                         'forgotten next time serial="ZD222LMDFV"'),
            "a lanternd start": self.SYSTEMD_START,
        }
        rc, out = self.verdict([self.jl(self.HANDED)])
        self.assertIn(f"{M}: ATTEMPT IN FLIGHT", out)
        for name, line in endings.items():
            with self.subTest(name):
                rc, out = self.verdict([self.jl(self.HANDED), line])
                self.assertEqual(rc, 0, out)
                self.assertIn(f"{M}: NO ATTEMPT IN FLIGHT", out)
                self.assertNotIn("ATTEMPT IN FLIGHT\n  ZD", out)
                # a hand-off after the ending is in flight again
                rc, out = self.verdict([self.jl(self.HANDED), line, self.jl(self.HANDED)])
                self.assertIn(f"{M}: ATTEMPT IN FLIGHT", out)
                self.assertNotIn("NO ATTEMPT", out)

    def test_journal_pin_an_attempt_it_cannot_place_is_unknown(self):  # fix1 S2
        cases = {
            "a result naming no phone": [self.jl(self.HANDED), self.jl(
                "unlock result ok=true reason=\"\"", "lantern::daemon::ipc")],
            "an ending naming no phone": [self.jl(self.HANDED),
                                          self.jl("saved PIN: no unlock result in time")],
            "a hand-off naming no phone": [self.jl("saved PIN: handed to the session")],
        }
        for name, lines in cases.items():
            with self.subTest(name):
                rc, out = self.verdict(lines)
                self.assertIn("UNKNOWN", out)
                self.assertNotIn("NO ATTEMPT IN FLIGHT", out)

    # fix1 S5: the filter is an allow-list; each test fails when its rule is widened.
    def test_journal_pin_prints_only_the_named_fields(self):
        line = self.jl('saved PIN: not stored serial="ZD222LMDFV" why=timed out '
                       'pkg=com.example.secretchat name="Bob\'s 4711" title="x" user=10 '
                       'text="hello"')
        rc, out = self.verdict([line])
        self.assertIn(f"{M} saved PIN: not stored why=timed out", out)
        for bad in ("secretchat", "com.example", "Bob", "4711", "title", "user", "hello",
                    "pkg", "name="):
            self.assertNotIn(bad, out)

    def test_journal_pin_prints_only_known_values(self):
        lines = [
            self.jl('unlock result serial="ZD222LMDFV" ok=maybe reason="lock/screen \\"x\\" 4711"',
                    "lantern::daemon::ipc"),
            self.jl('saved PIN: not used serial="ZD222LMDFV" why="secret word 2468"'),
            self.jl('saved PIN: forgotten serial="ZD222LMDFV" count=1234'),
            self.jl('remember PIN switched in Lantern serial="ZD222LMDFV" on=yes'),
            self.jl('saved PIN: not used serial="ZD222LMDFV" why="2 items"'),
            self.jl('saved PIN: forget failed serial="ZD222LMDFV" '
                    'why=bus error org.freedesktop.Secret.Error.IsLocked'),
            self.jl('saved PIN: not typed, kept serial="ZD222LMDFV" reason="lock state unknown"'),
        ]
        rc, out = self.verdict(lines)
        self.assertIn("unlock result ok=? reason=?", out)
        self.assertIn("saved PIN: not used why=?", out)
        self.assertIn("saved PIN: forgotten count=?", out)
        self.assertIn("remember PIN switched in Lantern on=?", out)
        self.assertIn("saved PIN: not used why=2 items", out)
        self.assertIn("why=bus error org.freedesktop.Secret.Error.IsLocked", out)
        self.assertIn("reason=lock state unknown", out)
        for bad in ("maybe", "lock/screen", "4711", "secret word", "2468", "1234", "yes"):
            self.assertNotIn(bad, out)

    def test_journal_pin_matches_a_phrase_only_as_the_message(self):
        lines = [
            self.jl('phone notification shown serial="ZD222LMDFV" why="unlock result" '
                    'pkg=x.y', "lantern::notifs"),
            self.jl('something else: saved PIN: stored serial="ZD222LMDFV"'),
            self.jl('saved PIN: storedness serial="ZD222LMDFV"'),
        ]
        rc, out = self.verdict(lines)
        self.assertEqual(rc, 0, out)  # final F1: a verdict, no hit
        self.assertIn("FOUND 0 pin line(s)", out)
        self.assertIn(f"{M}: NO HAND-OFF SINCE THE MARK", out)

    @staticmethod
    def window(message, target="lantern::daemon::catalog", level="WARN", pid="300",
               inv="0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f01", t="10:00:02"):
        """A journal entry of a window lanternd opened: same unit and invocation, its own pid
        and command line (made-up package)."""
        from datetime import datetime
        us = int(datetime.strptime(f"2026-11-23T{t}+0700", "%Y-%m-%dT%H:%M:%S%z").timestamp()
                 * 1e6)
        return {"__REALTIME_TIMESTAMP": str(us), "_PID": pid, "SYSLOG_IDENTIFIER": "lantern",
                "_COMM": "lantern", "_TRANSPORT": "stdout", "_SYSTEMD_INVOCATION_ID": inv,
                "_CMDLINE": "/home/u/.local/bin/lantern open --phone ZD222LMDFV com.example.app",
                "MESSAGE": f"  {level} {target}: {message}"}

    def daemon(self, message, target="lantern::unlock", pid="100",
               inv="0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f01", t="10:00:01", cmdline=True):
        e = self.window(message, target=target, level="INFO", pid=pid, inv=inv, t=t)
        e["_CMDLINE"] = "/home/u/.local/bin/lantern daemon"
        if not cmdline:
            del e["_CMDLINE"]
        return e

    def test_journal_pin_gives_every_known_phone_a_verdict(self):  # final F1 (a)
        stopped = ("2026-11-23T10:00:00+0700 h systemd[900]: Stopped lanternd.service - "
                   "Lantern Android application daemon.")
        started = ("2026-11-23T10:00:01+0700 h systemd[900]: Started lanternd.service - "
                   "Lantern Android application daemon.")
        for name, lines in (("only systemd's lines", [stopped, started]), ("no line", [])):
            with self.subTest(name):
                rc, out = self.verdict(lines)
                self.assertEqual(rc, 0, out)
                self.assertIn(f"{M}: NO HAND-OFF SINCE THE MARK", out)
                self.assertNotIn("NO PIN LINE", out)
                self.assertNotIn("NO ATTEMPT IN FLIGHT", out)
        # an attempt it can't place may be any phone's: no phone is told "no hand-off" then
        rc, out = self.verdict([self.daemon("saved PIN: handed to the session")])
        self.assertIn(f"{M}: UNKNOWN", out)
        self.assertNotIn("NO HAND-OFF", out)
        # a phone with a hand-off keeps its own verdict next to it
        rc, out = self.verdict([self.daemon(self.HANDED)], known=(M, X))
        self.assertIn(f"{M}: ATTEMPT IN FLIGHT", out)
        self.assertIn(f"{X}: NO HAND-OFF SINCE THE MARK", out)

    def test_journal_pin_a_late_result_never_ends_a_newer_attempt(self):  # final F4
        lines = [self.daemon('unlock result serial="ZD222LMDFV" ok=true reason=""',
                             target="lantern::daemon::ipc"),
                 self.daemon(self.HANDED, t="10:00:02"),
                 self.daemon('unlock result for no attempt serial="ZD222LMDFV" reason=""',
                             t="10:00:03")]
        rc, out = self.verdict(lines)
        self.assertIn(f"{M}: ATTEMPT IN FLIGHT", out)
        self.assertNotIn("NO ATTEMPT", out)

    def test_journal_pin_an_empty_invocation_id_is_not_a_restart(self):  # final R3-1
        lines = [self.daemon(self.HANDED),
                 self.daemon('device online serial="20e9318"', target="lantern::daemon", inv=""),
                 self.daemon('device online serial="20e9318"', target="lantern::daemon")]
        rc, out = self.verdict(lines)
        self.assertIn(f"{M}: ATTEMPT IN FLIGHT", out)
        self.assertNotIn("NO ATTEMPT", out)

    def test_journal_pin_a_windows_line_never_ends_an_attempt(self):  # fix3 item 1 (R2-1)
        handed = self.daemon(self.HANDED)
        probe = self.window("could not read catalogue entries")
        rc, out = self.verdict([handed, probe])
        self.assertIn(f"{M}: ATTEMPT IN FLIGHT", out)
        self.assertNotIn("NO ATTEMPT", out)
        rc, out = self.verdict([handed, probe, self.daemon('device online serial="20e9318"',
                                                           target="lantern::daemon")])
        self.assertIn(f"{M}: ATTEMPT IN FLIGHT", out)
        self.assertNotIn("NO ATTEMPT", out)

    def test_journal_pin_a_new_invocation_ends_the_attempt(self):  # fix3 item 1
        handed = self.daemon(self.HANDED)
        later = self.daemon('device online serial="20e9318"', target="lantern::daemon",
                            pid="200", inv="0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f02", t="10:00:05")
        rc, out = self.verdict([handed, later])
        self.assertIn(f"{M}: NO ATTEMPT IN FLIGHT", out)
        # a new pid in the same invocation is not a restart
        same = self.daemon('device online serial="20e9318"', target="lantern::daemon", pid="200")
        rc, out = self.verdict([handed, same])
        self.assertIn(f"{M}: ATTEMPT IN FLIGHT", out)
        self.assertNotIn("NO ATTEMPT", out)

    def test_journal_pin_an_unattributable_hand_off_is_unknown(self):  # fix3 item 1
        rc, out = self.verdict([self.daemon(self.HANDED, cmdline=False)])
        self.assertIn(f"{M}: UNKNOWN", out)
        self.assertNotIn("NO ATTEMPT", out)

    def test_journal_pin_a_windows_pin_phrase_is_not_read(self):  # fix3 item 1
        rc, out = self.verdict([self.window('saved PIN: stored serial="ZD222LMDFV"',
                                            target="lantern::unlock", level="INFO")])
        self.assertEqual(rc, 0, out)  # final F1: a verdict, no hit
        self.assertIn("FOUND 0 pin line(s)", out)
        self.assertIn(f"{M}: NO HAND-OFF SINCE THE MARK", out)
        rc, out = self.verdict([self.daemon(self.HANDED),
                                self.window('unlock result serial="ZD222LMDFV" ok=true',
                                            target="lantern::daemon::ipc", level="INFO")])
        self.assertIn(f"{M}: ATTEMPT IN FLIGHT", out)

    def test_journal_pin_refuses_a_journal_it_cannot_read_as_json(self):  # fix3 item 1
        with World(two_phones()) as w:
            w.record(M)
            w.update(lambda d: d.update(journal=[self.jl(self.HANDED)], journal_garbage=True))
            w.acc("record-pc")
            rc, out = w.acc("journal", "pin")
        self.assertEqual(rc, 2, out)
        self.assertIn("REFUSED", out)
        self.assertNotIn("FLIGHT", out)

    def test_journal_pin_reads_only_lanternds_own_lines(self):  # fix2 item 1 (N5)
        stored = 'saved PIN: stored serial="ZD222LMDFV"'
        others = [self.jl(stored, proc="kdialog[77]"),
                  self.jl(stored, proc="adb[78]"),
                  self.jl(stored, proc="lanternd-helper[79]"),
                  self.window(stored, target="lantern::window", pid="80"),
                  self.window(stored, target="lantern::unlock", pid="81"),
                  self.jl(stored, target="lantern::window::app"),
                  f"2026-11-23T10:00:01+0700 h systemd[900]: {stored}",
                  f"2026-11-23T10:00:01+0700 h lantern[1]: {stored}"]
        for line in others:
            with self.subTest(line):
                rc, out = self.verdict([line])
                self.assertEqual(rc, 0, out)  # final F1: a verdict, no hit
                self.assertIn("FOUND 0 pin line(s)", out)
                self.assertIn(f"{M}: NO HAND-OFF SINCE THE MARK", out)
        rc, out = self.verdict([self.jl(stored)])
        self.assertIn(f"{M} saved PIN: stored", out)

    def test_journal_pin_a_lanternd_restart_ends_the_attempt(self):  # fix2 item 2, fix3 form
        handed = self.daemon(self.HANDED)
        later = self.daemon('device online serial="20e9318"', target="lantern::daemon",
                            pid="200", inv="0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f02", t="10:00:05")
        rc, out = self.verdict([handed, later])
        self.assertIn(f"{M}: NO ATTEMPT IN FLIGHT", out)
        # the same lanternd, a window of it, or a process that is not lanternd: still in flight
        for line in (self.daemon('device online serial="20e9318"', target="lantern::daemon"),
                     self.window("window opened", target="lantern::window"),
                     self.jl("x", proc="kdialog[301]")):
            with self.subTest(str(line)):
                rc, out = self.verdict([handed, line])
                self.assertIn(f"{M}: ATTEMPT IN FLIGHT", out)
                self.assertNotIn("NO ATTEMPT", out)
        # an attempt it couldn't place is cleared by a lanternd restart too
        rc, out = self.verdict([self.daemon("saved PIN: handed to the session"), later])
        self.assertNotIn("UNKNOWN", out)

    def test_journal_pin_prints_only_known_serials(self):
        lines = [self.jl('saved PIN: stored serial="a/b c=d 1234 secret"'),
                 self.jl('saved PIN: stored serial="QX7700000"'),
                 self.jl('saved PIN: stored serial="ZD222LMDFV"')]
        rc, out = self.verdict(lines)
        self.assertEqual(out.count("? saved PIN: stored"), 2, out)
        self.assertIn(f"{M} saved PIN: stored", out)
        for bad in ("a/b", "secret", "1234", "QX7700000"):
            self.assertNotIn(bad, out)

    # The run sheet itself, end to end.
    SHEET_A = [  # the sheet's main path, in its order (Sahaj's Quit at 9c)
        ["record-pc"], ["record", X], ["record", M], ["zen", X], ["zen", M],
        ["run", "--log", "install.log", "--", "python3", "tools/build.py", "install"],
        ["phones"], ["journal", "access"],
        ["connect", M], ["heal-check", M], ["disconnect", M], ["same3", M],
        ["zen", X], ["run", "--log", "passA.log", "--", "python3", "-u", "tools/device_test.py"],
        ["settle", X, "ready"], ["undo-probe"], ["settle", X, "ready"],
        ["run", "--log", "passB.log", "--", "python3", "-u", "tools/device_test.py", "--pair",
         "--manual", "--only", "28", "29", "30", "31"],
        ["settle", X, "ready"], ["connect", M],
        ["run", "--log", "item38-moto.log", "--", "env", "LANTERN_SERIAL=ZD222LMDFV", "python3",
         "-u", "tools/device_test.py", "--only", "38"],
        ["listeners", M, "--want-companion"], ["pins", X], ["connect", X],
        ["run", "--log", "item39.log", "--", "python3", "-u", "tools/device_test.py", "--only",
         "39"],
        ["listeners", X, "--want-companion"], ["settle", X, "ready"], ["zen", X],
        ["run", "--log", "item42.log", "--", "python3", "-u", "tools/device_test.py",
         "--manual", "--only", "42"],
        ["journal", "click"], ["journal", "user10"],
        ["env"], ["restore-flags"],
        "QUIT", ["wait-down", X, M], ["flags"], ["same3", X], ["same3", M],
        ["listeners", X, "--want-companion"], ["listeners", M, "--want-companion"],
        ["pid", X], ["run", "--", "python3", "tools/device_test.py", "--restore-permissions"],
        ["pid", X], ["post", X], ["post", M], ["toml"],
        ["run", "--", "systemctl", "--user", "start", "lanternd"], ["reconnect"],
        ["choices"], ["unit"],
    ]

    def run_sheet(self, w, steps):
        log = []
        for step in steps:
            if step == "QUIT":
                w.quit()
                continue
            if step == ["restore-flags"]:
                w.clear_calls()  # from here on: the restore
            rc, out = w.acc(*step)
            log.append((step, rc, out))
        return log

    def test_the_sheet_scenario_xiaomi_waiting_motorola_live_ends_as_found(self):
        with World({X: phone_state(), M: phone_state(
                enabled=f"{GBOARD};1:{IME}", listeners="null")}) as w:
            w.record(M, live=True)
            w.update(lambda d: d.update(poison=True))  # the installed build journals it
            w.fake("start", M)
            w.update(lambda d: d.update(poison=False))
            log = self.run_sheet(w, self.SHEET_A)
            last = dict((" ".join(s), (rc, out)) for s, rc, out in log)
            self.assertEqual(last["choices"][0], 0, last["choices"][1])
            self.assertIn(f"{X}: AS FOUND: step 1 waiting", last["choices"][1])
            self.assertIn(f"{M}: AS FOUND: step 1 live", last["choices"][1])
            self.assertEqual(last["unit"][0], 0, last["unit"][1])
            for s in (X, M):
                self.assertEqual(last[f"same3 {s}"][0], 0, last[f"same3 {s}"][1])
                self.assertEqual(last[f"post {s}"][0], 0, last[f"post {s}"][1])
            self.assertEqual(last["undo-probe"][0], 0, last["undo-probe"][1])
            self.assertIn("leftover Lantern keyboard: yes", last[f"record {M}"][1])
            self.assertEqual(last[f"heal-check {M}"][0], 0)
            restore = [c["argv"] for c in w.calls() if c["tool"] == "lantern"]
            self.assertNotIn(["connect", X], restore)
            self.assertIn(["connect", M], restore)
            # the logs of the suite runs are in the backup directory
            self.assertIn("1/1 PASS", (w.dir / "passA.log").read_text())

    def test_the_sheet_scenario_xiaomi_live_motorola_off_ends_as_found(self):
        steps = [s for s in self.SHEET_A if s not in (["heal-check", M],)]
        with World(two_phones()) as w:
            w.record(X, live=True)
            w.fake("start", X)
            w.record(M, off=True)
            log = self.run_sheet(w, steps)
            last = dict((" ".join(s), (rc, out)) for s, rc, out in log)
            self.assertEqual(last["choices"][0], 0, last["choices"][1])
            self.assertIn(f"{X}: AS FOUND: step 1 live", last["choices"][1])
            self.assertIn(f"{M}: AS FOUND: step 1 off", last["choices"][1])
            self.assertIn(f"{M}: SET OFF", last["restore-flags"][1])
            self.assertEqual(last["unit"][0], 0, last["unit"][1])

    def test_every_acc_command_in_the_run_sheet_parses(self):
        text = (HERE.parent / "docs/HANDOFF.md").read_text()
        sheet = text[text.index("### Plan 5 + Plan 6 device acceptance"):
                     text.index("### Plan 4c device acceptance")]
        cmds = [c for c in re.findall(r"python3 tools/acc\.py --dir \S+ ([^`\n]+)", sheet)
                if not c.startswith("<")]  # the intro's `<subcommand>`
        self.assertGreater(len(cmds), 40)
        ap = acc.parser()
        for c in cmds:
            argv = c.split()
            with contextlib.redirect_stderr(io.StringIO()):
                try:
                    ap.parse_args(argv)
                except SystemExit:
                    self.fail(f"the sheet's `acc {c}` does not parse")
        for step in self.SHEET_A:
            if step != "QUIT":
                self.assertIn(" ".join(step), " ".join(" ".join(c.split()) for c in cmds),
                              f"the sheet lacks `{' '.join(step)}`")
        self.assertNotIn(".hermes", sheet)

    # The Plan 7 sheet (T4): after the Plan 5 + 6 sheet's step 1, its steps 1-7, ending with that
    # sheet's restore. Strings in capitals are Sahaj's actions.
    SHEET_7 = [
        # 1
        ["choices"], ["unit"], ["phones"], ["saved-pins", M, X], ["flags"],
        # 2, 3
        ["run", "--log", "install7.log", "--", "python3", "tools/build.py", "install"],
        ["phones"],
        ["run", "--log", "item20.log", "--", "python3", "-u", "tools/device_test.py", "--only",
         "20"],
        ["settle", X, "ready"],
        # 4
        ["zen", M],
        ["run", "--", "busctl", "--user", "get-property", "org.freedesktop.Notifications",
         "/org/freedesktop/Notifications", "org.freedesktop.Notifications", "Inhibited"],
        ["saved-pins", M], ["mark", "item43"],
        ["run", "--log", "item43.log", "--", "env", "LANTERN_SERIAL=ZD222LMDFV", "python3", "-u",
         "tools/device_test.py", "--manual", "--only", "43"],
        ["journal", "pin", "--since-mark", "item43"], ["saved-pins", M], ["flags"],
        # 5, with his OK
        ["phones"], ["connect", M], ["saved-pins", M], ["flags"], ["mark", "pin5"], "TICK",
        ["flags"],
        ["run", "--", "adb", "-s", "ZD222LMDFV", "shell", "input", "keyevent", "KEYCODE_SLEEP"],
        "COPY_AND_TYPE",
        ["journal", "pin", "--since-mark", "pin5"], ["saved-pins", M],
        ["disconnect", M], ["reboot", M], ["mark", "reboot7"], ["connect", M], "AUTO",
        ["journal", "pin", "--since-mark", "reboot7"],
        # 7: the gate, his choice (default: off), read again, then the Plan 5 + 6 sheet's step 9
        ["journal", "pin", "--since-mark", "item43"], ["flags"], ["saved-pins", M, X],
        "CHOICE",
        ["journal", "pin", "--since-mark", "item43"], ["flags"], ["saved-pins", M, X],
    ]
    SHEET_1 = [["record-pc"], ["record", X], ["record", M], ["zen", X], ["zen", M]]

    def run_sheet_7(self, w, keep=False, stop_at=None, in_flight=False):
        """Step 1 of the Plan 5 + 6 sheet, this sheet (to `stop_after`, then its stop recipe),
        his choice in step 7 (`keep`: the row stays ticked) and the Plan 5 + 6 restore."""
        restore = self.SHEET_A[self.SHEET_A.index(["env"]):]
        steps = list(self.SHEET_7)
        if stop_at is not None:  # stopped after steps[stop_at]: the box, then step 7
            head = steps[:stop_at + 1]
            if head[-1] == "AUTO" and in_flight:  # stopped while that attempt is in flight
                head[-1] = "AUTO_HANDED"
            steps = head + self.STOP_7 + steps[steps.index("CHOICE") - 3:]
        log = []

        def last_flags_say_ticked():
            out = next(out for s, rc, out in reversed(log) if s == "flags")
            line = next(l for l in out.splitlines() if l.startswith(M))
            return "remember_pin=True" in line

        if keep:
            restore = list(restore)
            gate = ["journal", "pin", "--since-mark", "item43"]
            restore.insert(restore.index(["restore-flags"]), gate)
            restore.insert(restore.index("QUIT"), gate)
            restore += [gate, ["flags"], ["saved-pins", M, X]]
        for step in self.SHEET_1 + steps + restore:
            if step == "QUIT":
                w.quit()
            elif step == "TICK":
                w.fake("tick", M)
            elif step == "COPY_AND_TYPE":
                w.fake("pin_item", M, True)
            elif step == "AUTO":
                w.fake("auto_unlock", M)
            elif step == "AUTO_HANDED":
                w.fake("auto_handed", M)
            elif step == "GATE":  # the box's in-flight gate: read, wait out an attempt, read
                rc, out = w.acc("journal", "pin", "--since-mark", "item43")
                log.append(("journal pin --since-mark item43", rc, out))
                if f"{M}: ATTEMPT IN FLIGHT" in out or "UNKNOWN" in out:
                    w.fake("auto_result", M)  # what the 60 s wait lets end
                    rc, out = w.acc("journal", "pin", "--since-mark", "item43")
                    log.append(("journal pin --since-mark item43", rc, out))
                # the sheet goes on only on one of its two go-on verdicts (final F1)
                if f"{M}: NO ATTEMPT IN FLIGHT" not in out:
                    assert f"{M}: NO HAND-OFF SINCE THE MARK" in out, out
            elif step in ("CHOICE", "UNTICK_IF_ON"):
                ticked = last_flags_say_ticked()  # decided from acc.py's own output
                if ticked and not keep:
                    w.fake("pin_item", M, False)
                elif keep and not ticked:
                    w.fake("tick", M)
            else:
                if step == ["restore-flags"]:
                    w.clear_calls()
                rc, out = w.acc(*step)
                log.append((" ".join(step), rc, out))
                if step[:2] == ["journal", "pin"] and "no mark" not in out:  # final F1: a
                    # verdict the sheet goes on with (its stop rule would end the run here)
                    self.assertTrue(f"{M}: NO ATTEMPT IN FLIGHT" in out or
                                    f"{M}: NO HAND-OFF SINCE THE MARK" in out, out)
                if step[0] == "saved-pins" and rc == 0:  # the count is the wallet's own
                    wl = w.load().get("wallet", {})
                    true = len(wl.get("items", {}).get(M, [])) + \
                        len(wl.get("locked_items", {}).get(M, []))
                    if M in step:
                        self.assertIn(f"{M}: {true} saved", out)
        return log

    # The sheet's "If you stop before the end" box: the in-flight gate, the reads, he unticks
    # a row he didn't choose; then step 7.
    STOP_7 = ["GATE", ["flags"],
              ["saved-pins", M, X], "UNTICK_IF_ON", ["flags"], ["saved-pins", M, X]]

    def check_end_7(self, log, keep=False, saved_at_end=0):
        outs = [(s, rc, out) for s, rc, out in log]
        saved = [(rc, out) for s, rc, out in outs if s.startswith("saved-pins")]
        for rc, out in saved:
            self.assertEqual(rc, 0, out)
            self.assertIn("wallet: open", out)
            self.assertNotIn("/org/", out)
        self.assertIn(f"{M}: {saved_at_end} saved", saved[-1][1])
        self.assertIn(f"{X}: 0 saved", saved[-1][1])
        pins = [out for s, rc, out in outs if s.startswith("journal pin")]
        self.assertTrue(f"{M}: NO ATTEMPT IN FLIGHT" in pins[-1] or
                        f"{M}: NO HAND-OFF SINCE THE MARK" in pins[-1], pins[-1])
        self.assertNotIn("UNKNOWN", pins[-1])
        flags = [out for s, rc, out in outs if s == "flags"]
        self.assertIn(f"remember_pin={keep}", [l for l in flags[-1].splitlines()
                                              if l.startswith(M)][0])
        for line in flags[-1].splitlines():
            self.assertIn("pin_rejected=False", line)
            if line.startswith(X):
                self.assertIn("remember_pin=False", line)
        last = dict((s, (rc, out)) for s, rc, out in outs)
        self.assertEqual(last["choices"][0], 0, last["choices"][1])
        self.assertEqual(last["unit"][0], 0, last["unit"][1])
        return outs, last

    def check_sheet_7(self, log):
        outs, last = self.check_end_7(log)
        saved = [(rc, out) for s, rc, out in outs if s.startswith("saved-pins")]
        self.assertEqual(len(saved), 7)
        self.assertIn(f"{M}: 1 saved", saved[4][1])  # after step 5's typed PIN
        self.assertIn(f"{M}: 1 saved", saved[5][1])  # step 7, before his choice
        for i in (0, 1, 2, 3, 6):
            self.assertIn(f"{M}: 0 saved", saved[i][1])
        pins = [out for s, rc, out in outs if s.startswith("journal pin")]
        self.assertIn("saved PIN: stored", pins[0])
        self.assertIn("saved PIN: forgotten count=1", pins[0])
        self.assertIn("saved PIN: stored", pins[1])
        self.assertIn("saved PIN: unlocked the phone", pins[2])
        self.assertIn(f"{M}: NO ATTEMPT IN FLIGHT", pins[2])
        self.assertIn("saved PIN: forgotten count=1", pins[4].split("saved PIN: unlocked")[-1])
        flags = [out for s, rc, out in outs if s == "flags"]
        self.assertIn("remember_pin=False", flags[0])
        self.assertIn("remember_pin=True", flags[4])  # step 5, after his tick
        self.assertEqual(last["reboot ZD222LMDFV"][0], 0, last["reboot ZD222LMDFV"][1])
        return last

    def test_the_plan7_sheet_xiaomi_waiting_motorola_live_ends_as_found(self):  # T4
        with World(two_phones()) as w:
            w.record(M, live=True)
            w.fake("start", M)
            last = self.check_sheet_7(self.run_sheet_7(w))
            self.assertIn(f"{X}: AS FOUND: step 1 waiting", last["choices"][1])
            self.assertIn(f"{M}: AS FOUND: step 1 live", last["choices"][1])
            restore = [c["argv"] for c in w.calls() if c["tool"] == "lantern"]
            self.assertNotIn(["connect", X], restore)

    def test_the_plan7_sheet_xiaomi_live_motorola_off_ends_as_found(self):  # T4
        with World(two_phones()) as w:
            w.record(X, live=True)
            w.fake("start", X)
            w.record(M, off=True)
            last = self.check_sheet_7(self.run_sheet_7(w))
            self.assertIn(f"{X}: AS FOUND: step 1 live", last["choices"][1])
            self.assertIn(f"{M}: AS FOUND: step 1 off", last["choices"][1])
            self.assertIn(f"{M}: SET OFF", last["restore-flags"][1])
            restore = [c["argv"] for c in w.calls() if c["tool"] == "lantern"]
            self.assertNotIn(["connect", M], restore)

    def test_the_plan7_sheet_ends_with_the_row_he_chose(self):  # fix1 S3, fix2 N3
        with World(two_phones()) as w:
            w.record(M, live=True)
            w.fake("start", M)
            log = self.run_sheet_7(w, keep=True)
            outs, last = self.check_end_7(log, keep=True, saved_at_end=1)
            self.assertIn(f"{M}: AS FOUND: step 1 live", last["choices"][1])
            names = [s for s, rc, out in log]
            # kept: a fresh in-flight read right before 9b and before 9c's Quit ...
            for at in ("restore-flags", "wait-down ZD222LMDFV 20e9318"):
                i = names.index(at if at != "wait-down ZD222LMDFV 20e9318" else
                                next(n for n in names if n.startswith("wait-down")))
                gate = [n for n in names[:i] if n == "journal pin --since-mark item43"]
                self.assertTrue(gate)
                self.assertEqual(names[i - 1], "journal pin --since-mark item43", at)
                self.assertIn(f"{M}: NO ATTEMPT IN FLIGHT", log[i - 1][2])
            # ... and the report re-reads flags and saved-pins after 9h, behind a fresh gate
            after = names[names.index("reconnect"):]
            self.assertEqual(after[after.index("flags") - 1], "journal pin --since-mark item43")
            unit = names.index("unit")
            self.assertIn("flags", names[names.index("reconnect"):])
            self.assertTrue(any(n.startswith("saved-pins") for n in
                                names[names.index("reconnect"):]))
            del unit

    def test_the_plan7_sheet_stopped_anywhere_leaves_no_row_and_no_item(self):  # fix1 S3
        item43 = self.SHEET_7.index(["run", "--log", "item43.log", "--", "env",
                                     "LANTERN_SERIAL=ZD222LMDFV", "python3", "-u",
                                     "tools/device_test.py", "--manual", "--only", "43"])
        stops = {"right after mark item43": item43 - 1, "after item 43": item43 + 1,
                 "after his tick": self.SHEET_7.index("TICK"),
                 "after the stored PIN": self.SHEET_7.index("COPY_AND_TYPE"),
                 "after the automatic unlock": self.SHEET_7.index("AUTO")}
        stops = {name: (at, False) for name, at in stops.items()}
        stops["during the automatic unlock"] = (self.SHEET_7.index("AUTO"), True)
        for name, (at, flying) in stops.items():
            with self.subTest(name), World(two_phones()) as w:
                w.record(M, live=True)
                w.fake("start", M)
                log = self.run_sheet_7(w, stop_at=at, in_flight=flying)
                outs, last = self.check_end_7(log)
                self.assertIn(f"{M}: AS FOUND: step 1 live", last["choices"][1])
                gate = [out for s, rc, out in log if s == "journal pin --since-mark item43"]
                if flying:  # the box saw the attempt and waited for it
                    self.assertIn(f"{M}: ATTEMPT IN FLIGHT", gate[1])
                    self.assertNotIn("NO ATTEMPT", gate[1])
                    self.assertIn(f"{M}: NO ATTEMPT IN FLIGHT", gate[2])
                # the end as the world has it, not as acc.py printed it
                r = w.load()
                record = json.loads((w.home / ".local/state/lantern/devices" /
                                     f"{M}.json").read_text())
                self.assertFalse(record.get("remember_pin"), name)
                self.assertFalse(record.get("pin_rejected"), name)
                self.assertEqual(r.get("wallet", {}).get("items", {}).get(M, []), [], name)

    @staticmethod
    def plan7_sheet():
        text = (HERE.parent / "docs/HANDOFF.md").read_text()
        return text[text.index("### Plan 7 device acceptance"):
                    text.index("### Plan 5 + Plan 6 device acceptance")]

    @staticmethod
    def plan7_step(sheet, n):
        m = re.search(rf"(?ms)^{n}\. \*\*(.*?)(?=^\d\. \*\*|^\*\*Check while)", sheet)
        return m.group(0)

    def test_plan7_step_0_states_the_true_pin_cost(self):  # fix1 S1
        step0 = " ".join(self.plan7_step(self.plan7_sheet(), 0).split()).replace(" > ", " ")
        for words in ("up to four times", "Twice in Lantern's dialog", "on the phone itself",
                      "Each re-run of item 43 is one more PIN",
                      "after the reboot, you type it once more", "Every mistype counts",
                      "with a PIN the phone accepted minutes earlier", "lockout"):
            self.assertIn(words, step0)
        sheet = self.plan7_sheet()
        for n in (4, 5):
            self.assertIn("possibly", self.plan7_step(sheet, n).split("**PIN:**")[1][:80])

    def test_plan7_sheet_has_a_stop_recipe_and_asks_his_choice(self):  # fix1 S3, S10
        sheet = self.plan7_sheet()
        box = sheet[sheet.index("> **If you stop before the end**"):]
        box = " ".join(box[:box.index("\n\n**")].split()).replace(" > ", " ")
        for words in ("journal pin --since-mark item43", "NO", "ATTEMPT IN FLIGHT", "unticks",
                      "saved-pins ZD222LMDFV 20e9318", "0", "step 7"):
            self.assertIn(words, box)
        step7 = " ".join(self.plan7_step(sheet, 7).split())
        for words in ("stay ticked", "If you don't say", "Off (the default, as step 1 found it)",
                      "On (his choice)", "pin_rejected` must be as step 1 found it",
                      "the one way it clears"):
            self.assertIn(words, step7)

    def test_plan7_sheet_says_where_the_plan_5_6_acceptance_stands(self):  # fix1 S4, D2
        sheet = " ".join(self.plan7_sheet().split())
        for words in ("2026-11-22", "~/lantern-acceptance", "Never re-run its step 1",
                      "its step 9", "merge Plans 5 and 6", "rebase `plan7-saved-pin`",
                      "full gate", "What each sheet owns"):
            self.assertIn(words, sheet)
        self.assertLess(sheet.index("Finish the Plan 5 + 6 sheet"),
                        sheet.index("Then this sheet"))

    def test_plan7_sheet_says_item_42_b_is_open(self):  # fix2 D8 / N1
        text = (HERE.parent / "docs/HANDOFF.md").read_text()
        stand = " ".join(text[:text.index("### Plan 7 device acceptance")].split())
        sheet = " ".join(self.plan7_sheet().split())
        nxt = " ".join(text[text.index("## Next"):text.index("## Android users")].split())
        for where, body in (("where things stand", stand), ("the sheet", sheet),
                            ("Next 2", nxt)):
            with self.subTest(where):
                self.assertIn("item 42 part A", body)
                self.assertIn("42 B", body)
                self.assertIn("not observed", body)
                self.assertNotIn("items 39 and 42 on the Xiaomi passed", body)
                self.assertNotIn("Xiaomi items passed (Pass A, items 39 and 42)", body)

    def test_the_backup_directory_stays_until_the_plan7_restore(self):  # fix2 N2
        text = (HERE.parent / "docs/HANDOFF.md").read_text()
        sheet = " ".join(self.plan7_sheet().split())
        self.assertIn("Keep `~/lantern-acceptance` until this sheet's step 7 has finished",
                      sheet)
        p56 = " ".join(text[text.index("### Plan 5 + Plan 6 device acceptance"):
                            text.index("### Plan 4c device acceptance")].split())
        self.assertIn("not before the Plan 7 sheet's step 7 has finished", p56)

    def test_plan7_sheet_keep_branch_gates_the_restore(self):  # fix2 N3
        step7 = " ".join(self.plan7_step(self.plan7_sheet(), 7).split())
        keep = step7[step7.index("**On (his choice):**"):]
        for words in ("before 9b", "before 9c", "`journal pin --since-mark item43`",
                      "After 9h", "`flags`", "`saved-pins ZD222LMDFV`", "types it once more"):
            self.assertIn(words, keep)
        # fix3 R2-3: the read after 9h waits for a fresh NO ATTEMPT IN FLIGHT
        after9h = keep[keep.index("After 9h"):]
        self.assertLess(after9h.index("`journal pin --since-mark item43`"),
                        after9h.index("`flags`"))
        self.assertIn("wait 60 s and read again", after9h)

    def test_plan7_sheet_quotes_item_43s_texts_of_the_base(self):  # fix2 refresh
        sheet = " ".join(self.plan7_sheet().split())
        dt = (HERE / "device_test.py").read_text()
        name = "edge 50 pro"
        quoted = {
            f"\"Remember {name}'s PIN\" is still on: untick it in Lantern's tray menu.":
                "is still on: untick it in Lantern's tray menu.",
            f"A saved PIN for {name} is still in KDE Wallet: lanternd deletes it at {name}'s "
            f"next connection, or tick and untick \"Remember {name}'s PIN\" in Lantern's tray "
            "menu once.": "is still in KDE Wallet: lanternd deletes it at",
            "Plug edge 50 pro in first: its row is not listed while it is off adb.":
                "in first: its row is not listed while it is off adb.",
        }
        for text, fragment in quoted.items():
            self.assertIn(fragment, dt)
            self.assertIn(text, sheet)
        self.assertIn("75 s", sheet)
        for gone in ("kwalletmanager5", "item(s) for ZD222LMDFV left in KDE Wallet",
                     "WARNING: … is still on"):
            self.assertNotIn(gone, sheet)
        # a reconnect mid-attempt: no `unlock result`, the attempt ends as the code logs it
        self.assertIn("`saved PIN: a new session before its result`", sheet)
        self.assertIn("`saved PIN: not used why=not sent`", sheet)

    def test_plan7_sheet_gates_accept_no_hand_off_and_have_a_stop_rule(self):  # final F1
        sheet = " ".join(self.plan7_sheet().split()).replace(" > ", " ")
        box = sheet[sheet.index("**If you stop before the end**"):
                    sheet.index("**Rules added for this sheet:**")]
        step7 = " ".join(self.plan7_step(self.plan7_sheet(), 7).split())
        for where, body in (("stop box", box), ("step 7", step7)):
            with self.subTest(where):
                self.assertIn("`ZD222LMDFV: NO HAND-OFF SINCE THE MARK`", body)
                self.assertIn("stop rule", body)
        rules = sheet[sheet.index("**Rules added for this sheet:**"):sheet.index("0. **Tell")]
        for words in ("**Stop rule.**", "`REFUSED`", "an `UNKNOWN: …` line in place of the report",
                      "three reads 60 s apart", "restore nothing",
                      "tell him what is still on", "let him decide"):
            self.assertIn(words, rules)
        # each mark of this sheet says why no attempt can be in flight when it is written
        for name in ("item43", "pin5", "reboot7"):
            self.assertRegex(sheet, rf"`mark {name}` is written [^.]*no attempt can be in "
                                    rf"flight")

    def test_plan7_sheet_unticks_or_deletes_with_the_motorola_away(self):  # final F2
        sheet = " ".join(self.plan7_sheet().split()).replace(" > ", " ")
        box = sheet[sheet.index("**If you stop before the end**"):
                    sheet.index("**Rules added for this sheet:**")]
        step7 = " ".join(self.plan7_step(self.plan7_sheet(), 7).split())
        off = step7[step7.index("**Off (the default"):step7.index("**On (his choice):**")]
        for where, body in (("stop box", box), ("step 7 Off", off)):
            with self.subTest(where):
                for words in ("listed only while the Motorola is plugged in",
                              "start it first", "`saved-pins ZD222LMDFV`",
                              "row still ticked, nothing stored",
                              "before he types a PIN into Lantern's dialog",
                              "a PIN typed with the row ticked is saved again"):
                    self.assertIn(words, body)
        self.assertNotIn("Nothing of this sheet is left on his PC or phones unless he chose it",
                         box)

    def test_plan7_sheet_expects_the_no_saved_pin_line_and_not_settled(self):  # final F7, F9
        sheet = self.plan7_sheet()
        for n in (4, 5):
            with self.subTest(step=n):
                self.assertIn("`saved PIN: not used why=no saved PIN`",
                              " ".join(self.plan7_step(sheet, n).split()))
        step5 = " ".join(self.plan7_step(sheet, 5).split())
        self.assertIn("`NOT SETTLED`", step5)
        step0 = " ".join(self.plan7_step(sheet, 0).split()).replace(" > ", " ")
        self.assertIn("item 43 replaces your PC clipboard", step0)
        self.assertIn("Motorola's clipboard", step0)

    def test_plan7_sheet_quotes_journal_pin_without_its_mark(self):  # fix2 item 5 (N2')
        with World() as w:
            rc, out = w.acc("journal", "pin", "--since-mark", "item43")
        self.assertEqual(rc, 2, out)
        said = out.strip()
        step7 = " ".join(self.plan7_step(self.plan7_sheet(), 7).split())
        self.assertIn(f"``{said}``", step7)
        self.assertIn("don't run that `mark`", step7)
        self.assertNotIn("no PIN line at all", step7)

    def test_plan7_sheet_names_no_collection_path_and_gates_the_reads(self):  # fix1 S6-S11
        sheet = self.plan7_sheet()
        self.assertNotIn("kdewallet", sheet)
        steps = self.SHEET_7
        # S8: counts before the install, and before his tick
        self.assertLess(steps.index(["saved-pins", M, X]), steps.index(
            ["run", "--log", "install7.log", "--", "python3", "tools/build.py", "install"]))
        tick = steps.index("TICK")
        self.assertIn(["saved-pins", M], steps[tick - 5:tick])
        # no disconnect or restore while an attempt may be in flight
        for at in (steps.index(["disconnect", M]), steps.index("CHOICE")):
            reads = [s for s in steps[:at] if isinstance(s, list) and s[:2] == ["journal", "pin"]]
            self.assertTrue(reads)
            self.assertGreater(steps.index(reads[-1], max(0, at - 4)), at - 4)
        step5 = " ".join(self.plan7_step(sheet, 5).split())
        self.assertLess(step5.index("replaces your PC clipboard"), step5.index("Ctrl+C"))
        self.assertIn("Smart Lock", step5)
        self.assertIn("don't force it", step5)
        self.assertIn("`saved PIN: rejected by the phone; forgetting it`", step5)  # S7
        self.assertIn("unplugged or kept out", sheet)  # S11
        self.assertIn("skip steps 4 and 5", sheet)

    def test_every_acc_command_in_the_plan7_sheet_parses_and_reads_no_secret(self):  # T4
        text = (HERE.parent / "docs/HANDOFF.md").read_text()
        sheet = text[text.index("### Plan 7 device acceptance"):
                     text.index("### Plan 5 + Plan 6 device acceptance")]
        cmds = [" ".join(c.split()) for c in
                re.findall(r"python3 tools/acc\.py --dir ~/lantern-acceptance ([^`\n]+)", sheet)]
        self.assertGreater(len(cmds), 25)
        ap = acc.parser()
        for c in cmds:
            with contextlib.redirect_stderr(io.StringIO()):
                try:
                    ap.parse_args(c.split())
                except SystemExit:
                    self.fail(f"the sheet's `acc {c}` does not parse")
        for step in self.SHEET_7:
            if isinstance(step, list):
                self.assertIn(" ".join(step), cmds, f"the sheet lacks `{' '.join(step)}`")
        for word in ("journalctl", "kill-server", "undo-setup", ".hermes", "GetSecret"):
            self.assertFalse(word in sheet, f"the Plan 7 sheet names {word!r}")
        # the sheet's commands: only acc.py lines, none of which reaches the wallet except
        # through `saved-pins`, monitors a bus or reconnects adb
        lines = [l for l in "".join(re.findall(r"```sh\n(.*?)```", sheet, re.S)).splitlines()
                 if l.strip()]
        self.assertGreater(len(lines), 25)
        for line in lines:
            self.assertTrue(line.strip().startswith(
                "python3 tools/acc.py --dir ~/lantern-acceptance "), line)
            for word in ("adb reconnect", "secret-tool", "kwallet-query", "monitor",
                         "org.freedesktop.secrets", "SearchItems", "Unlock"):
                self.assertNotIn(word, line)
        # every busctl and adb line goes through the tool's clean environment
        for line in sheet.splitlines():
            if re.search(r"\b(busctl|adb -s)\b.*\b(get-property|shell)\b", line) and \
                    line.lstrip().startswith(("python3", "busctl", "adb")):
                self.assertIn("tools/acc.py --dir ~/lantern-acceptance run --", line)
        # no phone serial but the two HANDOFF already carries (a Motorola-style serial: ten
        # capitals and digits)
        serials = {s for s in re.findall(r"\b[A-Z0-9]{10}\b", sheet)
                   if re.search(r"\d", s) and re.search(r"[A-Z]", s)}
        self.assertEqual(serials, {M})

    def test_the_sheets_stop_recipe_matches_the_suite_and_not_its_wrapper(self):  # A3
        text = (HERE.parent / "docs/HANDOFF.md").read_text()
        sheet = text[text.index("### Plan 5 + Plan 6 device acceptance"):
                     text.index("### Plan 4c device acceptance")]
        found = re.findall(r"pgrep\s+-a?f\s+'([^']+)'", sheet)
        self.assertEqual(len(found), 2, found)  # the kill and the wait
        self.assertIn(f"kill $(pgrep -f '{found[0]}')\n", sheet)
        patterns = set(found)
        self.assertEqual(len(patterns), 1, patterns)
        pattern = re.compile(patterns.pop())  # pgrep -f: an extended regex over argv joined
        suite = ["python3 -u tools/device_test.py",
                 "python3 -u tools/device_test.py --pair --manual --only 28 29 30 31",
                 "python3 -u tools/device_test.py --only 38",  # `env` execs python3
                 "python3 tools/device_test.py --restore-permissions"]
        others = ["python3 tools/acc.py --dir /home/u/lantern-acceptance run --log passA.log -- "
                  "python3 -u tools/device_test.py",
                  "/bin/bash -c kill $(pgrep -f '^python3 (-u )?tools/device_test[.]py')",
                  "python3 -m unittest tools/test_device_test.py"]
        for line in suite:
            self.assertTrue(pattern.search(line), line)
        for line in others:
            self.assertFalse(pattern.search(line), line)
        self.assertNotIn("kill $(pgrep -f 'tools/device_test[.]py')", sheet)
        # no raw journal read in the sheet: it would print his apps' packages
        self.assertNotIn("journalctl", sheet)


# ---- Plan 8a: a11y, procs and mcp ---------------------------------------------------------------

MARKER = f"acc-marker-{os.getpid()}-zq7"
# A 64x48 PNG's signature and IHDR (the rest of the picture is never read).
PNG64 = __import__("base64").b64encode(
    b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR" + (64).to_bytes(4, "big") + (48).to_bytes(4, "big")
    + b"\x08\x02\x00\x00\x00" + b"\x00" * 40).decode()
PRIVATE_PKG = "net.example.private"
SETTINGS_WIN = {"win": 3, "serial": X, "pkg": "com.android.settings", "user": 0,
                "label": "Settings", "w": 720, "h": 1440, "opened": True}
PRIVATE_WIN = {"win": 5, "serial": X, "pkg": PRIVATE_PKG, "user": 10, "label": MARKER,
               "w": 720, "h": 1440, "opened": True}
TREE = [{"class": "android.widget.FrameLayout", "bounds": [0, 0, 720, 1440], "flags": []},
        {"class": "android.widget.TextView", "text": MARKER, "desc": MARKER, "res": MARKER,
         "bounds": [0, 0, 720, 100], "flags": ["clickable"]},
        {"class": "android.widget.TextView", "text": "Battery", "bounds": [0, 100, 720, 200],
         "flags": ["clickable"]},
        {"class": "android.widget.EditText", "text": "Cancel", "bounds": [0, 200, 720, 300],
         "flags": ["editable", "password"]},
        {"class": "android.widget.Button", "text": "Cancel", "bounds": [0, 300, 720, 400],
         "flags": ["clickable"]}]


def mcp_world(**mcp):
    """A world with the Xiaomi connected (ready, its record known) and lantern mcp's state."""
    w = World(two_phones())
    w.__enter__()
    w.record(X, live=True)
    w.record(M)
    w.fake("start", X)
    w.update(lambda d: d.update(mcp=dict({"windows": [SETTINGS_WIN, PRIVATE_WIN],
                                          "tree": TREE, "png": PNG64}, **mcp))
             or d["phones"][X]["settings"].update({"secure/accessibility_enabled": "0",
                                                   "system/accelerometer_rotation": "1",
                                                   "system/user_rotation": "0"}))
    return w


class Plan8aTests(unittest.TestCase):

    def setUp(self):
        self.w = mcp_world()
        self.addCleanup(self.w.__exit__, None, None, None)

    def mcp(self, *argv):
        return self.w.acc("mcp", *argv)

    def rpc(self):
        """The (method, tool, arguments) lantern mcp got, in order."""
        return [(c["argv"][0], c["argv"][1], json.loads(c["argv"][2]))
                for c in self.w.calls() if c["tool"] == "mcp-rpc"]

    def tools_called(self):
        return [t for m, t, _ in self.rpc() if m == "tools/call"]

    def lantern_argvs(self):
        return [c["argv"] for c in self.w.calls() if c["tool"] == "lantern"]

    def assertNoPrivate(self, out):
        for word in (MARKER, PRIVATE_PKG, "Private", "net.example", "label", "Reader"):
            self.assertNotIn(word, out)

    # a11y
    def test_a11y_prints_the_setting_and_a_count_never_a_service_name(self):
        rc, out = self.w.acc("a11y", X)
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.splitlines(), [f"{X} accessibility_enabled: 0",
                                            f"{X} bound services: 2",
                                            f"{X} accelerometer_rotation: 1",
                                            f"{X} user_rotation: 0"])
        self.assertNoPrivate(out)
        adb = [c["argv"] for c in self.w.calls() if c["tool"] == "adb"]
        self.assertEqual(adb, [["-s", X, "shell", "settings get secure accessibility_enabled"
                                f" && echo {acc.END}"],
                               ["-s", X, "shell", f"dumpsys accessibility && echo {acc.END}"],
                               ["-s", X, "shell", "settings get system accelerometer_rotation"
                                f" && echo {acc.END}"],
                               ["-s", X, "shell", "settings get system user_rotation"
                                f" && echo {acc.END}"]])
        self.assertEqual(writes(self.w.calls()), [])

    def test_a11y_both_outcomes_garbage_and_adb_errors(self):
        dump = A11Y_DUMP_FOR_TESTS
        cases = {
            "on, none bound": ({"secure/accessibility_enabled": "1"},
                               {"a11y_dump": dump.replace(
                                   dump[dump.index("Bound services:{"):
                                        dump.index("     Enabled services:")],
                                   "Bound services:{}\n")}, 0, ["1", "0"]),
            "absent": ({"secure/accessibility_enabled": "null"}, {}, 2, ["UNKNOWN", "2"]),
            "garbage value": ({"secure/accessibility_enabled": "7"}, {}, 2, ["UNKNOWN", "2"]),
            "garbage dump": ({}, {"a11y_dump": "Service[label=" + MARKER + "]"}, 2,
                             ["0", "UNKNOWN"]),
            "cut list": ({}, {"a11y_dump": dump[:dump.index("Service[label=net")]
                              + "\n     Enabled services:{}"}, 2, ["0", "UNKNOWN"]),
            "no user 0": ({}, {"a11y_dump": dump.replace("{id=0,", "{id=3,")}, 2,
                          ["0", "UNKNOWN"]),
            "dumpsys fails": ({}, {"a11y_fails": True}, 2, ["0", "UNKNOWN"]),
        }
        for name, (settings, phone, want_rc, words) in cases.items():
            with self.subTest(name):
                self.w.update(lambda d: (d["phones"][X]["settings"].update(settings),
                                         d["phones"][X].update(phone)))
                rc, out = self.w.acc("a11y", X)
                self.assertEqual(rc, want_rc, out)
                lines = out.splitlines()
                self.assertTrue(lines[0].startswith(f"{X} accessibility_enabled: {words[0]}"),
                                out)
                self.assertTrue(lines[1].startswith(f"{X} bound services: {words[1]}"), out)
                self.assertNoPrivate(out)
                self.w.update(lambda d: (d["phones"][X]["settings"].update(
                    {"secure/accessibility_enabled": "0"}), [d["phones"][X].pop(k, None) for k in
                                                              ("a11y_dump", "a11y_fails")]))
        self.w.update(lambda d: d.update(adb_broken=True))
        rc, out = self.w.acc("a11y", X)
        self.assertEqual(rc, 2, out)
        self.assertEqual([l.split(": ")[1].split()[0] for l in out.splitlines()],
                         ["UNKNOWN"] * 4)
        self.assertNotIn("Traceback", out)

    def test_procs_counts_the_helpers_threads_and_uiautomator_pids(self):
        rc, out = self.w.acc("procs", X)
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.splitlines(), [f"{X} helper threads: 21 (pid 4321)",
                                            f"{X} uiautomator: NONE"])
        adb = [c["argv"] for c in self.w.calls() if c["tool"] == "adb"]
        self.assertEqual(adb[0], ["-s", X, "shell", acc.HELPER_THREADS])
        self.assertIn("pgrep -f '^app_process / dev[.]lantern[.]helper[.]Main serve '",
                      acc.HELPER_THREADS)  # never the Cleanup or --forget process
        self.w.update(lambda d: d["phones"][X].update(threads=27, uia_pids=[555, 556]))
        rc, out = self.w.acc("procs", X)
        self.assertEqual(out.splitlines(), [f"{X} helper threads: 27 (pid 4321)",
                                            f"{X} uiautomator: pids 555 556"])
        rc, out = self.w.acc("procs", M)  # no session there
        self.assertEqual(rc, 1, out)
        self.assertIn(f"{M} helper threads: NO HELPER", out)
        self.w.update(lambda d: d.update(adb_broken=True))
        rc, out = self.w.acc("procs", X)
        self.assertEqual(rc, 2, out)
        self.assertIn("helper threads: UNKNOWN", out)
        self.assertIn("uiautomator: UNKNOWN", out)
        self.assertEqual(writes(self.w.calls()), [])

    # mcp: the session's shape
    def test_mcp_runs_lantern_mcp_with_its_argument_vector_and_lists_windows_first(self):
        self.assertEqual(acc.MCP_ARGV, ("lantern", "mcp"))
        self.w.clear_calls()
        rc, out = self.mcp("read_tree", '{"window": 3}')
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.splitlines(), [
            "read_tree: ok", "window 3: nodes 5, with text 4, truncated false, size 720x1440"])
        self.assertEqual(self.lantern_argvs(), [["mcp"], ["status"]])
        self.assertEqual([(m, t) for m, t, _ in self.rpc()], [
            ("initialize", None), ("notifications/initialized", None),
            ("tools/call", "list_windows"), ("tools/call", "read_tree")])
        self.assertNoPrivate(out)

    def test_mcp_without_list_windows_first_would_be_no_window(self):  # the fake is faithful
        self.w.clear_calls()
        s = None
        with mock.patch.dict(os.environ, {"FAKE_WORLD": str(self.w.world)}):
            s = acc.McpSession(10)
            try:
                s.initialize()
                ok, body, _ = s.call("read_tree", {"window": 3})
            finally:
                s.close()
        self.assertFalse(ok)
        self.assertEqual(body["error"], "no_window")

    def test_mcp_never_prints_a_text_label_or_another_apps_package(self):
        self.w.update(lambda d: d["mcp"].update(apps=[
            {"pkg": PRIVATE_PKG, "user": 10, "label": MARKER, "work": True},
            {"pkg": "com.android.settings", "user": 0, "label": "Settings", "work": False},
            {"pkg": MARKER + ".x", "user": 0, "label": MARKER, "work": False}]))
        outs = {}
        for argv in (["list_phones"], ["list_windows"], ["list_apps", json.dumps({"serial": X})],
                     ["read_tree", '{"window": 5}'], ["screenshot", '{"window": 3}']):
            rc, out = self.mcp(*argv)
            self.assertEqual(rc, 0, out)
            self.assertNoPrivate(out)
            self.assertNotIn(PNG64[:12], out)
            outs[argv[0]] = out
        self.assertIn(f"  {X} ready locked=false windows=3,5", outs["list_phones"])
        self.assertIn(f"  {M} waiting locked=false windows=none", outs["list_phones"])
        self.assertIn(f"  window 3 {X} user 0 com.android.settings 720x1440 opened=true",
                      outs["list_windows"])
        self.assertIn(f"  window 5 {X} user 10 another app 720x1440 opened=true",
                      outs["list_windows"])
        self.assertIn("apps: 3 (user 0: 2, user 10: 1), synced=true", outs["list_apps"])
        self.assertIn("window 3: png 64x48, scale 1, size 720x1440", outs["screenshot"])

    def test_mcp_prints_a_serial_only_when_a_device_record_names_it(self):
        (self.w.home / ".local/state/lantern/devices" / f"{M}.json").unlink(missing_ok=True)
        rc, out = self.mcp("list_phones")
        self.assertIn(f"  {X} ready", out)
        self.assertIn("  ? waiting", out)
        self.assertNotIn(M, out)

    def test_mcp_read_only_tools_send_nothing_else_and_write_nothing(self):
        self.w.clear_calls()
        for argv in (["list_phones"], ["list_windows", json.dumps({"serial": X})],
                     ["list_apps", json.dumps({"serial": X})], ["read_tree", '{"window": 3}'],
                     ["screenshot", '{"window": 3}'],
                     ["list_notifications", json.dumps({"serial": X})]):
            self.assertEqual(self.mcp(*argv)[0], 0)
        self.assertEqual(set(self.tools_called()), set(acc.MCP_READ_ONLY))
        self.assertEqual(writes(self.w.calls()), [])

    # mcp: each result word
    def test_mcp_each_result_word(self):
        self.w.update(lambda d: d["mcp"].update(errors={"tap": {
            "error": "user_active", "message": MARKER, "retry_ms": 1200}}))
        rc, out = self.mcp("tap", '{"window": 3, "x": 10, "y": 20}')
        self.assertEqual((rc, out.strip()), (1, "tap: user_active (retry_ms 1200)"))
        self.w.update(lambda d: d["mcp"].update(errors={"read_tree": {
            "error": "ui_in_use", "message": "UI automation is in use by another tool"}}))
        rc, out = self.mcp("read_tree", '{"window": 3}')
        self.assertEqual((rc, out.strip()), (1, "read_tree: ui_in_use"))
        self.w.update(lambda d: d["mcp"].update(errors={"read_tree": {"error": MARKER}}))
        rc, out = self.mcp("read_tree", '{"window": 3}')
        self.assertEqual((rc, out.strip()), (1, "read_tree: ?"))
        self.w.update(lambda d: d["mcp"].pop("errors"))
        self.w.clear_calls()
        rc, out = self.mcp("tap", '{"window": 9, "x": 1, "y": 1}')
        self.assertEqual(rc, 1, out)
        self.assertTrue(out.startswith("NO WINDOW: lanternd lists no window 9"), out)
        self.assertEqual(self.tools_called(), ["list_windows"])
        rc, out = self.mcp("press_key", '{"window": 3, "key": "back"}')
        self.assertEqual(out.splitlines(), ["press_key: ok", "window 3 done, size 720x1440"])
        rc, out = self.mcp("close_window", '{"window": 3}')
        self.assertEqual(out.splitlines(), ["close_window: ok", "window 3 closed"])
        for argv in (["connect_phone", json.dumps({"serial": X})], ["no_such_tool"],
                     ["read_tree", "not json"], ["read_tree", "[3]"],
                     ["read_tree", '{"window": "3"}'], ["list_apps", '{"serial": "-x;y"}']):
            with self.subTest(argv):
                rc, out = self.mcp(*argv)
                self.assertEqual(rc, 2, out)
                self.assertTrue(out.startswith("REFUSED: "), out)
        self.w.update(lambda d: d.update(up=False))
        rc, out = self.mcp("list_phones")
        self.assertEqual((rc, out.strip()), (1, "list_phones: not_connected"))

    def test_mcp_refuses_a_phone_that_is_not_ready(self):
        self.w.clear_calls()
        for argv in (["list_apps", json.dumps({"serial": M})],
                     ["open_app", json.dumps({"serial": M, "package": "com.android.settings"})],
                     ["list_apps", json.dumps({"serial": "QQQ"})]):
            with self.subTest(argv):
                rc, out = self.mcp(*argv)
                self.assertEqual(rc, 2, out)
                self.assertTrue(out.startswith("ABSENT: "), out)
        self.assertNotIn(["mcp"], self.lantern_argvs())  # no session was even started
        # a window's phone: the session lists it, then the phone must be ready
        self.w.update(lambda d: d["mcp"]["windows"].append(dict(SETTINGS_WIN, win=8, serial=M)))
        self.w.clear_calls()
        rc, out = self.mcp("tap", '{"window": 8, "x": 1, "y": 1}')
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith(f"ABSENT: {M} is waiting in lanternd"), out)
        self.assertEqual(self.tools_called(), ["list_windows"])
        self.w.fake("end", X)  # the Xiaomi's session ends: its window 3 is refused too
        self.w.clear_calls()
        rc, out = self.mcp("read_tree", '{"window": 3}')
        self.assertTrue(out.startswith("ABSENT: "), out)
        self.assertEqual(self.tools_called(), ["list_windows"])

    def test_mcp_a_hung_lantern_mcp_is_answered_by_the_tools_own_limit(self):
        for hang in (True, "forever"):
            with self.subTest(hang=hang):
                self.w.update(lambda d: d["mcp"].update(hang=hang))
                t0 = __import__("time").monotonic()
                rc, out = self.mcp("list_phones", "--secs", "1")
                took = __import__("time").monotonic() - t0
                self.assertEqual(rc, 2, out)
                self.assertTrue(out.startswith("TIMEOUT: `lantern mcp` did not answer "
                                               "initialize within 1 s"), out)
                self.assertLess(took, 10)

    def test_mcp_a_missing_lantern_is_a_word(self):
        with mock.patch.dict(os.environ, {"PATH": "/nonexistent"}):
            rc, out = self.mcp("list_phones")
        self.assertEqual(rc, 2, out)
        self.assertEqual(out.strip(), "UNKNOWN: `lantern mcp` could not start "
                                      "(FileNotFoundError)")

    # --element-text
    def test_mcp_element_text_reads_the_tree_in_the_same_session_and_prints_only_the_id(self):
        self.w.clear_calls()
        rc, out = self.mcp("tap", '{"window": 3}', "--element-text", "Cancel")
        self.assertEqual(rc, 0, out)
        # the password field with that text is skipped: element 4, not 3
        self.assertEqual(out.splitlines(), [
            "element 1:4 (by text, from a tree read in this session)", "tap: ok",
            "window 3 done, size 720x1440"])
        rpc = [(t, a) for m, t, a in self.rpc() if m == "tools/call"]
        self.assertEqual(rpc, [("list_windows", {}), ("read_tree", {"window": 3}),
                               ("tap", {"window": 3, "element": "1:4"})])
        # the marker's own element: picked, and the text is still not printed
        rc, out = self.mcp("long_press", '{"window": 3, "ms": 2000}', "--element-text", MARKER)
        self.assertEqual(rc, 0, out)
        self.assertIn("element 1:1 ", out)
        self.assertNoPrivate(out)

    def test_mcp_element_text_without_a_match_touches_nothing(self):
        self.w.clear_calls()
        rc, out = self.mcp("tap", '{"window": 3}', "--element-text", "Batt")
        self.assertEqual(rc, 1, out)
        self.assertTrue(out.startswith("NO ELEMENT: window 3's tree has no element with that "
                                       "text; nothing sent"), out)
        self.assertNotIn("Batt", out)
        self.assertEqual(self.tools_called(), ["list_windows", "read_tree"])
        self.w.update(lambda d: d["mcp"].update(errors={"read_tree": {"error": "ui_in_use"}}))
        rc, out = self.mcp("tap", '{"window": 3}', "--element-text", "Battery")
        self.assertEqual((rc, out.strip()), (1, "NO ELEMENT: read_tree: ui_in_use; nothing sent"))
        for argv in (["tap", '{"window": 3, "x": 1}', "--element-text", "Battery"],
                     ["read_tree", '{"window": 3}', "--element-text", "Battery"],
                     ["tap", '{"window": 3}', "--element-text", ""]):
            with self.subTest(argv):
                rc, out = self.mcp(*argv)
                self.assertEqual(rc, 2, out)
                self.assertTrue(out.startswith("REFUSED: "), out)

    # --package-file
    def test_mcp_package_file_reaches_only_lantern_mcps_stdin(self):
        pkg = PRIVATE_PKG + ".work"
        self.w.dir.mkdir(parents=True, exist_ok=True)
        (self.w.dir / "r2-package").write_text(pkg + "\n")
        self.w.clear_calls()
        rc, out = self.mcp("open_app", json.dumps({"serial": X, "user": 10}), "--package-file",
                           "r2-package")
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.splitlines(), ["open_app: ok", "window 7 reused=false"])
        self.assertNotIn(pkg, out)
        self.assertNoPrivate(out)
        for c in self.w.calls():
            if c["tool"] != "mcp-rpc":
                self.assertNotIn(pkg, json.dumps(c["argv"]), c)
        self.assertEqual(self.lantern_argvs(), [["status"], ["mcp"]])
        opened = [a for m, t, a in self.rpc() if t == "open_app"]
        self.assertEqual(opened, [{"serial": X, "user": 10, "package": pkg}])  # through stdin
        # the absolute path of the same file is fine too
        self.assertEqual(self.mcp("open_app", json.dumps({"serial": X}), "--package-file",
                                  str(self.w.dir / "r2-package"))[0], 0)

    def test_mcp_package_file_refusals_print_nothing_of_the_file(self):
        self.w.dir.mkdir(parents=True, exist_ok=True)
        (self.w.dir / "bad").write_text(MARKER + " two words\n")
        outside = self.w.root / "outside"
        outside.write_text(PRIVATE_PKG)
        cases = [["open_app", json.dumps({"serial": X}), "--package-file", "bad"],
                 ["open_app", json.dumps({"serial": X}), "--package-file", str(outside)],
                 ["open_app", json.dumps({"serial": X}), "--package-file", "../outside"],
                 ["open_app", json.dumps({"serial": X}), "--package-file", "missing"],
                 ["open_app", json.dumps({"serial": X, "package": "a.b"}), "--package-file",
                  "bad"],
                 ["list_apps", json.dumps({"serial": X}), "--package-file", "bad"]]
        self.w.clear_calls()
        for argv in cases:
            with self.subTest(argv):
                rc, out = self.mcp(*argv)
                self.assertEqual(rc, 2, out)
                self.assertTrue(out.startswith("REFUSED: "), out)
                self.assertNoPrivate(out)
        self.assertNotIn(["mcp"], self.lantern_argvs())

    # test-screen and test-text (R6)
    def test_test_screen_on_and_off_read_back(self):
        rc, out = self.w.acc("test-screen", X, "on")
        self.assertEqual((rc, out.strip()), (0, f"{X} TEST SCREEN ON"))
        am = [c["argv"] for c in self.w.calls() if c["tool"] == "adb" and "am broadcast" in
              c["argv"][-1]]
        self.assertEqual(am, [["-s", X, "shell", "am broadcast --user 0 -n "
                               "dev.lantern.companion/.LinkReceiver -a "
                               "dev.lantern.companion.TEST_ACTIVITY --es enabled true"]])
        self.assertTrue(self.w.phone(X)["test_screen"])
        rc, out = self.w.acc("test-screen", X, "off")
        self.assertEqual((rc, out.strip()), (0, f"{X} TEST SCREEN OFF"))
        self.assertFalse(self.w.phone(X)["test_screen"])
        # on only while the phone is ready; off works on any attached phone
        rc, out = self.w.acc("test-screen", M, "on")
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith(f"ABSENT: {M} is waiting"), out)
        self.assertNotIn("test_screen", self.w.phone(M))
        self.assertEqual(self.w.acc("test-screen", M, "off")[0], 0)
        self.w.update(lambda d: d["phones"][X].update(test_screen_stuck_off=True))
        rc, out = self.w.acc("test-screen", X, "on")
        self.assertEqual(rc, 1, out)
        self.assertIn("MISMATCH", out)
        self.w.update(lambda d: d["phones"][X].update(no_companion=True))
        rc, out = self.w.acc("test-screen", X, "off")
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith("UNKNOWN: "), out)

    def test_test_text_says_seen_only_for_the_last_line_and_prints_no_other_text(self):
        self.assertEqual(self.w.acc("test-text", X, "r6 one two")[0], 1)
        self.w.update(lambda d: d["phones"][X].update(test_lines=[
            "notif=x display=3", "text=" + MARKER, "text=r6 one", "text=r6 one two"]))
        rc, out = self.w.acc("test-text", X, "r6 one two")
        self.assertEqual((rc, out.strip()), (0, f"{X} SEEN: the test screen's last text is "
                                               "'r6 one two'"))
        rc, out = self.w.acc("test-text", X, "r6 one")
        self.assertEqual(rc, 1, out)
        self.assertIn("NOT SEEN", out)
        self.w.update(lambda d: d["phones"][X].update(test_lines=["text=r6 one two",
                                                                  "text=" + MARKER]))
        rc, out = self.w.acc("test-text", X, "r6 one two")
        self.assertEqual(rc, 1, out)
        self.assertNoPrivate(out)
        adb = [c["argv"] for c in self.w.calls() if c["tool"] == "adb"]
        self.assertIn(["-s", X, "shell", f"logcat -d -s LanternTest && echo {acc.END}"], adb)
        self.assertEqual(writes(self.w.calls()), [])

    # a11y: the rotation keys (final review F2), --record and --compare (step 1 and R10)
    def test_a11y_records_its_four_values_once_and_compares_them(self):
        rc, out = self.w.acc("a11y", X, "--record")
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.splitlines()[-1], f"RECORDED: {X}: accessibility_enabled 0, bound "
                                               "services 2, accelerometer_rotation 1, "
                                               "user_rotation 0")
        rc, out = self.w.acc("a11y", X, "--record")
        self.assertEqual(rc, 2, out)
        self.assertIn("REFUSED", out)
        self.assertIn("never overwritten", out)
        rc, out = self.w.acc("a11y", X, "--compare")
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.splitlines()[-1], f"{X} SAME AS RECORDED")
        self.w.update(lambda d: d["phones"][X]["settings"].update(
            {"system/user_rotation": "1"}))
        rc, out = self.w.acc("a11y", X, "--compare")
        self.assertEqual(rc, 1, out)
        self.assertIn(f"{X} DIFFERS: user_rotation was 0, now 1", out)
        self.assertNotIn("SAME AS RECORDED", out)
        self.assertEqual(writes(self.w.calls()), [])  # nothing written to the phone
        rc, out = self.w.acc("a11y", M, "--compare")  # nothing recorded for it
        self.assertEqual(rc, 2, out)
        self.assertIn("nothing recorded", out)

    def test_a11y_absent_rotation_is_a_value_and_garbage_records_nothing(self):
        self.w.update(lambda d: d["phones"][X]["settings"].update(
            {"system/user_rotation": "null"}))
        rc, out = self.w.acc("a11y", X)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"{X} user_rotation: absent", out)
        self.w.update(lambda d: d["phones"][X]["settings"].update(
            {"system/accelerometer_rotation": "7"}))
        rc, out = self.w.acc("a11y", X, "--record")
        self.assertEqual(rc, 2, out)
        self.assertIn(f"{X} accelerometer_rotation: UNKNOWN", out)
        self.assertIn("NOT RECORDED", out)
        self.assertFalse((self.w.dir / f"a11y-{X}.json").exists())
        rc, out = self.w.acc("a11y", X, "--record", "--compare")
        self.assertEqual(rc, 2, out)

    def test_a11y_unknown_bound_services_still_records_and_compares_the_three_settings(self):
        # Residual R-C (FD-N1): a dumpsys layout the tool doesn't know leaves the three settings
        # recorded and judged; bound services alone is recorded as UNKNOWN and never compared.
        self.w.update(lambda d: d["phones"][X].update({"a11y_dump": "no such layout"}))
        rc, out = self.w.acc("a11y", X, "--record")
        self.assertEqual(rc, 0, out)
        self.assertIn(f"{X} bound services: UNKNOWN", out)
        self.assertEqual(out.splitlines()[-1], f"RECORDED: {X}: accessibility_enabled 0, bound "
                                               "services UNKNOWN, accelerometer_rotation 1, "
                                               "user_rotation 0")
        rc, out = self.w.acc("a11y", X, "--compare")
        self.assertEqual(rc, 0, out)
        self.assertIn(f"{X} bound services: not compared (unknown at R1)", out)
        self.assertEqual(out.splitlines()[-1], f"{X} SAME AS RECORDED")
        self.w.update(lambda d: d["phones"][X].pop("a11y_dump"))  # readable now: still skipped
        rc, out = self.w.acc("a11y", X, "--compare")
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.splitlines()[-1], f"{X} SAME AS RECORDED")
        self.w.update(lambda d: d["phones"][X]["settings"].update(
            {"system/user_rotation": "1"}))
        rc, out = self.w.acc("a11y", X, "--compare")
        self.assertEqual(rc, 1, out)
        self.assertIn(f"{X} DIFFERS: user_rotation was 0, now 1", out)
        self.assertNotIn("SAME AS RECORDED", out)
        self.assertNotIn("DIFFERS: bound services", out)
        self.assertEqual(writes(self.w.calls()), [])
        # A setting UNKNOWN still records nothing.
        self.w.update(lambda d: d["phones"][M].update({"a11y_dump": "no such layout"}))
        self.w.update(lambda d: d["phones"][M]["settings"].update(
            {"system/accelerometer_rotation": "7"}))
        rc, out = self.w.acc("a11y", M, "--record")
        self.assertEqual(rc, 2, out)
        self.assertIn("NOT RECORDED", out)
        self.assertFalse((self.w.dir / f"a11y-{M}.json").exists())

    # holder and kill-holder (R1b, the stop box, R10: the holder's own printed pid only)
    def holder_log(self, *lines):
        self.w.dir.mkdir(parents=True, exist_ok=True)
        (self.w.dir / "holder.log").write_text("".join(l + "\n" for l in lines))

    def test_holder_compares_the_pid_its_own_shell_printed_with_pidof(self):
        cases = [([555], 0, f"{X} HOLDER PID 555: SAME PID (uiautomator: pids 555)"),
                 ([555, 777], 1, f"{X} HOLDER PID 555: LISTED WITH OTHERS (uiautomator: pids "
                                 "555 777)"),
                 ([777], 1, f"{X} HOLDER PID 555: DIFFERENT PID (uiautomator: pids 777)"),
                 ([], 1, f"{X} HOLDER PID 555: NOT RUNNING (uiautomator: NONE)")]
        # a restarted holder appends: the last printed pid is the one that counts
        self.holder_log("holder pid 111", "EXIT 0: adb -s x shell …", "holder pid 555")
        for pids, want_rc, want in cases:
            with self.subTest(pids=pids):
                self.w.update(lambda d: d["phones"][X].update(uia_pids=pids))
                rc, out = self.w.acc("holder", X)
                self.assertEqual((rc, out.strip()), (want_rc, want))
        self.assertEqual(writes(self.w.calls()), [])
        for body in ("", "holder pid x\n", "holder pid 55 5\n"):
            with self.subTest(body=body):
                (self.w.dir / "holder.log").write_text(body)
                rc, out = self.w.acc("holder", X)
                self.assertEqual(rc, 2, out)
                self.assertTrue(out.startswith(f"{X} NO HOLDER PID: "), out)
        (self.w.dir / "holder.log").unlink()
        rc, out = self.w.acc("holder", X)
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith(f"{X} NO HOLDER PID: "), out)
        self.holder_log("holder pid 555")
        self.w.update(lambda d: d.update(adb_broken=True))
        rc, out = self.w.acc("holder", X)
        self.assertEqual(rc, 2, out)
        self.assertIn("UNKNOWN", out)

    def kills(self):
        return [c["argv"] for c in self.w.calls() if c["tool"] == "phone:kill"]

    def test_kill_holder_kills_only_the_pid_its_own_shell_printed(self):
        self.holder_log("holder pid 555")
        self.w.update(lambda d: d["phones"][X].update(uia_pids=[555, 777]))
        self.w.clear_calls()
        rc, out = self.w.acc("kill-holder", X)
        self.assertEqual((rc, out.strip()), (0, f"{X} KILLED HOLDER PID 555 (uiautomator: pids "
                                                "777)"))
        self.assertEqual(self.kills(), [["555"]])
        self.assertEqual(self.w.phone(X)["uia_pids"], [777])  # the other one untouched
        # not listed (another pid, or none): nothing is killed
        for pids, want_rc, word in (([777], 1, "NOTHING KILLED"), ([], 0, "NOTHING TO KILL")):
            with self.subTest(pids=pids):
                self.w.update(lambda d: d["phones"][X].update(uia_pids=pids))
                self.w.clear_calls()
                rc, out = self.w.acc("kill-holder", X)
                self.assertEqual(rc, want_rc, out)
                self.assertTrue(out.startswith(f"{X} {word}: holder pid 555 "), out)
                self.assertEqual(self.kills(), [])
        # no printed pid: nothing is killed, whatever pidof lists
        self.holder_log("EXIT 1: adb …")
        self.w.update(lambda d: d["phones"][X].update(uia_pids=[555]))
        self.w.clear_calls()
        rc, out = self.w.acc("kill-holder", X)
        self.assertEqual(rc, 2, out)
        self.assertEqual(self.kills(), [])
        # the kill fails, or the pid stays listed: NOT KILLED, said as such
        self.holder_log("holder pid 555")
        self.w.update(lambda d: d.update(kill_fails=True))
        rc, out = self.w.acc("kill-holder", X)
        self.assertEqual(rc, 1, out)
        self.assertTrue(out.startswith(f"{X} NOT KILLED: holder pid 555"), out)
        self.assertEqual(self.w.phone(X)["uia_pids"], [555])

    def test_kill_holder_is_not_read_only_and_holder_is(self):
        self.assertIn("holder", acc.READ_ONLY)
        self.assertNotIn("kill-holder", acc.READ_ONLY)

    # locked (R7: the PC's lock state from logind, read only)
    def test_locked_reads_the_lockedhint_of_this_users_graphical_session(self):
        uid = str(os.getuid())
        other = str(os.getuid() + 1)
        cases = [
            ([{"id": "2", "User": uid, "Type": "wayland", "LockedHint": "no"}], 1, "NOT LOCKED"),
            ([{"id": "2", "User": uid, "Type": "wayland", "LockedHint": "yes"}], 0, "LOCKED"),
            ([{"id": "c1", "User": uid, "Type": "tty", "LockedHint": "yes"},
              {"id": "2", "User": uid, "Type": "wayland", "LockedHint": "no"}], 1, "NOT LOCKED"),
            ([{"id": "3", "User": other, "Type": "wayland", "LockedHint": "yes"},
              {"id": "2", "User": uid, "Type": "x11", "LockedHint": "no"}], 1, "NOT LOCKED"),
            ([{"id": "c1", "User": uid, "Type": "tty", "LockedHint": "no"}], 2, "UNKNOWN"),
            ([{"id": "2", "User": uid, "Type": "wayland", "LockedHint": "maybe"}], 2, "UNKNOWN"),
            ([{"id": "2", "User": uid, "Type": "wayland"}], 2, "UNKNOWN"),
        ]
        for sessions, want_rc, word in cases:
            with self.subTest(sessions=sessions):
                self.w.update(lambda d: d.update(sessions=sessions))
                rc, out = self.w.acc("locked")
                self.assertEqual(rc, want_rc, out)
                self.assertRegex(out.strip(), rf"^\d\d:\d\d:\d\d {word}\b")
        self.w.update(lambda d: d.update(loginctl_fails=True))
        rc, out = self.w.acc("locked")
        self.assertEqual(rc, 2, out)
        self.assertIn("UNKNOWN", out)
        self.assertEqual(writes(self.w.calls()), [])
        self.assertIn("locked", acc.READ_ONLY)

    def test_locked_wait_returns_once_locked_and_says_not_locked_at_its_end(self):
        self.w.update(lambda d: d.update(lock_after=3))
        rc, out = self.w.acc("locked", "--wait", "30")
        self.assertEqual(rc, 0, out)
        self.assertRegex(out.strip(), r"^\d\d:\d\d:\d\d LOCKED \(after \d+ s\)$")
        self.w.update(lambda d: (d.pop("lock_after"), d.pop("sessions", None)))
        rc, out = self.w.acc("locked", "--wait", "0.05")
        self.assertEqual(rc, 1, out)
        self.assertRegex(out.strip(), r"^\d\d:\d\d:\d\d NOT LOCKED \(waited \d+ s\)$")

    # windows-save and windows-new (R1, R7, R10, the stop box: which windows came since)
    def test_windows_new_lists_only_windows_since_the_save_and_marks_the_sheets_own(self):
        self.w.update(lambda d: d["mcp"].update(track=True))
        rc, out = self.w.acc("windows-save", "r1")
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.strip(), "SAVED: windows-r1.json: 2 windows (3, 5), lanternd pid "
                                      "4001")
        rc, out = self.w.acc("windows-new", "r1")
        self.assertEqual((rc, out.strip()), (0, "NO NEW WINDOWS since r1 (2 listed)"))
        rc, out = self.mcp("open_app", json.dumps({"serial": X, "package":
                                                   "com.android.settings"}))
        self.assertIn("window 7 reused=false", out)
        # a window that came another way (his own, or an open whose answer was lost)
        self.w.update(lambda d: d["mcp"]["windows"].append(dict(PRIVATE_WIN, win=9)))
        rc, out = self.w.acc("windows-new", "r1")
        self.assertEqual(rc, 1, out)
        self.assertEqual(out.splitlines(), [
            "NEW WINDOWS since r1: 2",
            f"  window 7 {X} user 0 com.android.settings 720x1440 opened=true (opened by this "
            "sheet)",
            f"  window 9 {X} user 10 another app 720x1440 opened=true (not opened by this sheet)"])
        self.assertNoPrivate(out)
        # a lanternd restart closes every window: all listed now came after the save
        self.w.update(lambda d: d.update(mainpid=5000))
        rc, out = self.w.acc("windows-new", "r1")
        self.assertEqual(rc, 1, out)
        self.assertIn("lanternd restarted since r1", out)
        self.assertIn("NEW WINDOWS since r1: 4", out)
        self.assertIn("(not opened by this sheet)", out)  # ids of another lanternd run
        self.assertEqual([c for c in writes(self.w.calls()) if c["tool"] != "mcp-rpc"], [])

    def test_windows_save_never_overwrites_and_new_needs_a_save(self):
        self.assertEqual(self.w.acc("windows-save", "r1")[0], 0)
        rc, out = self.w.acc("windows-save", "r1")
        self.assertEqual(rc, 2, out)
        self.assertIn("REFUSED", out)
        rc, out = self.w.acc("windows-new", "r9")
        self.assertEqual(rc, 2, out)
        self.assertIn("nothing saved", out)
        for bad in ("../x", "a b", ""):
            with self.subTest(bad=bad):
                rc, out = self.w.acc("windows-save", bad)
                self.assertEqual(rc, 2, out)
        self.w.update(lambda d: d.update(up=False))
        rc, out = self.w.acc("windows-new", "r1")
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith("UNKNOWN"), out)
        self.assertIn("windows-new", acc.READ_ONLY)
        self.assertNotIn("windows-save", acc.READ_ONLY)

    # suite-state (R1: the suite's state file reads cleanly before the first item that writes it)
    def test_suite_state_reads_cleanly_or_says_unreadable_and_never_touches_it(self):
        f = self.w.home / ".local/state/lantern-device-test/state.json"
        rc, out = self.w.acc("suite-state")
        self.assertEqual((rc, out.strip()), (0, "SUITE STATE FILE: NONE (the suite starts a new "
                                                "one)"))
        f.parent.mkdir(parents=True)
        f.write_text(json.dumps({"post_notifications": {X: False}, "agent_owed": {
            "dumps": [], "windows": [{"key": "k", "item": "44"}]}}))
        rc, out = self.w.acc("suite-state")
        self.assertEqual((rc, out.strip()), (0, "SUITE STATE FILE: READS CLEANLY (1 permission "
                                                "original, 1 agent record owed)"))
        for body in ("{not json " + MARKER, "[1]", json.dumps({"post_notifications": [X]}),
                     json.dumps({"post_notifications": {X: "no"}}),
                     json.dumps({"agent_owed": [1]})):
            with self.subTest(body=body):
                f.write_text(body)
                rc, out = self.w.acc("suite-state")
                self.assertEqual(rc, 1, out)
                self.assertTrue(out.startswith("SUITE STATE FILE: UNREADABLE ("), out)
                self.assertNoPrivate(out)
                self.assertNotIn(X, out)
                self.assertEqual(f.read_text(), body)
        self.assertIn("suite-state", acc.READ_ONLY)


    def test_suite_state_end_fails_while_something_is_owed(self):
        f = self.w.home / ".local/state/lantern-device-test/state.json"
        self.assertEqual(self.w.acc("suite-state", "--end")[0], 0)          # no file
        f.parent.mkdir(parents=True)
        # granted before: not owed
        f.write_text(json.dumps({"post_notifications": {X: True}}))
        self.assertEqual(self.w.acc("suite-state", "--end")[0], 0)
        for body, n, m in (({"post_notifications": {X: False}}, 1, 0),
                           ({"agent_owed": {"dumps": [], "windows": [{"key": "k"}]}}, 0, 1)):
            f.write_text(json.dumps(body))
            rc, out = self.w.acc("suite-state", "--end")
            self.assertEqual(rc, 1, out)
            self.assertTrue(out.startswith(f"SUITE STATE FILE: OWED ({n} permission revoke"), out)
            self.assertNotIn(X, out)
            # without --end: as before
            self.assertEqual(self.w.acc("suite-state")[0], 0)
        self.assertEqual(json.loads(f.read_text()), body)                    # never written
        self.assertEqual(out.strip(), "SUITE STATE FILE: OWED (0 permission revokes, 1 agent "
                         "record): run device_test.py --restore-permissions with lanternd down, "
                         "then this again")
        # Without --end the three outputs stay byte for byte (the UNREADABLE one pinned whole).
        f.write_text("{not json")
        for argv in (("suite-state",), ("suite-state", "--end")):
            rc, out = self.w.acc(*argv)
            self.assertEqual((rc, out), (1, "SUITE STATE FILE: UNREADABLE (not JSON): the "
                                            "suite's permission and agent items refuse to run "
                                            "with it; don't edit or delete it by hand: show it "
                                            "to the controller\n"))

    def test_wait_down_names_an_owed_revoke(self):
        self.w.quit()
        rc, out = self.w.acc("wait-down", X, "--secs", "1")
        self.assertEqual((rc, len(out.strip().splitlines())), (0, 1), out)
        f = self.w.home / ".local/state/lantern-device-test/state.json"
        f.parent.mkdir(parents=True)
        f.write_text(json.dumps({"post_notifications": {X: False}}))
        rc, out = self.w.acc("wait-down", X, "--secs", "1")
        self.assertEqual(rc, 0, out)
        self.assertEqual(len(out.strip().splitlines()), 2, out)
        self.assertEqual(out.strip().splitlines()[1],
                         "PERMISSIONS OWED: 1 (lanternd is down now: run -- python3 "
                         "tools/device_test.py --restore-permissions)")

    def test_suite_state_counts_and_exact_end_words_are_read_only(self):
        # Catch counting True as debt, losing dump records, changing ordinary
        # bytes, leaking serial/private values, and silently restoring debt.
        f = self.w.home / ".local/state/lantern-device-test/state.json"
        self.w.clear_calls()
        self.assertEqual(acc.suite_state(), (None, None))
        self.assertEqual(self.w.acc("suite-state", "--end"),
                         (0, "SUITE STATE FILE: NONE (the suite starts a new one)\n"))
        self.assertFalse(f.exists())
        f.parent.mkdir(parents=True)
        cases = (
            ({"post_notifications": {X: True, M: True}}, (2, 0, 0),
             "SUITE STATE FILE: READS CLEANLY (2 permission originals, 0 agent records owed)\n",
             0, "SUITE STATE FILE: READS CLEANLY (2 permission originals, 0 agent records owed)\n"),
            ({"post_notifications": {X: False, M: True}}, (2, 0, 1),
             "SUITE STATE FILE: READS CLEANLY (2 permission originals, 0 agent records owed)\n",
             1, "SUITE STATE FILE: OWED (1 permission revoke, 0 agent records): run "
             "device_test.py --restore-permissions with lanternd down, then this again\n"),
            ({"agent_owed": {"dumps": [{"path": MARKER}], "windows": []}}, (0, 1, 0),
             "SUITE STATE FILE: READS CLEANLY (0 permission originals, 1 agent record owed)\n",
             1, "SUITE STATE FILE: OWED (0 permission revokes, 1 agent record): run "
             "device_test.py --restore-permissions with lanternd down, then this again\n"),
            ({"post_notifications": {X: False, M: False}, "agent_owed": {
                "dumps": [{"path": MARKER}], "windows": [{"key": PRIVATE_PKG}]}}, (2, 2, 2),
             "SUITE STATE FILE: READS CLEANLY (2 permission originals, 2 agent records owed)\n",
             1, "SUITE STATE FILE: OWED (2 permission revokes, 2 agent records): run "
             "device_test.py --restore-permissions with lanternd down, then this again\n"),
        )
        for body, counts, ordinary, rc, end in cases:
            with self.subTest(counts=counts):
                raw = (" \n" + json.dumps(body, indent=2) + "\n ").encode()
                f.write_bytes(raw)
                self.assertEqual(acc.suite_state(), (counts, None))
                self.assertEqual(self.w.acc("suite-state"), (0, ordinary))
                self.assertEqual(self.w.acc("suite-state", "--end"), (rc, end))
                self.assertEqual(f.read_bytes(), raw)
                for private in (X, M, MARKER, PRIVATE_PKG):
                    self.assertNotIn(private, ordinary + end)
        self.assertEqual(self.w.calls(), [])

    def test_suite_state_end_rejects_invalid_originals_without_edit_or_disclosure(self):
        # Catch accepting false-like originals, malformed agent lists or corrupt
        # JSON in end mode. Invalid data is not zero debt.
        f = self.w.home / ".local/state/lantern-device-test/state.json"
        f.parent.mkdir(parents=True)
        cases = (("{not json " + MARKER, "not JSON"),
                 ("[]", "not a JSON object"),
                 (json.dumps({"post_notifications": {X: 0}}),
                  "post_notifications is not an object of true/false"),
                 (json.dumps({"post_notifications": {X: None}}),
                  "post_notifications is not an object of true/false"),
                 (json.dumps({"agent_owed": {"dumps": MARKER}}),
                  "agent_owed is not an object of lists"))
        self.w.clear_calls()
        for body, reason in cases:
            with self.subTest(reason=reason, body=body):
                raw = body.encode()
                f.write_bytes(raw)
                for args in (("suite-state",), ("suite-state", "--end")):
                    rc, out = self.w.acc(*args)
                    self.assertEqual((rc, out), (1, f"SUITE STATE FILE: UNREADABLE ({reason}): "
                                     "the suite's permission and agent items refuse to run with "
                                     "it; don't edit or delete it by hand: show it to the controller\n"))
                    self.assertEqual(f.read_bytes(), raw)
                    for private in (X, M, MARKER, PRIVATE_PKG):
                        self.assertNotIn(private, out)
        self.assertEqual(self.w.calls(), [])

    def test_wait_down_warns_only_after_release_and_never_revokes(self):
        # Catch warning on failure/True-only/bad state, missing warning on owed
        # state, file edits, or a reporting command invoking restoration.
        f = self.w.home / ".local/state/lantern-device-test/state.json"
        f.parent.mkdir(parents=True)
        raw = json.dumps({"post_notifications": {X: False, M: False}}).encode()
        f.write_bytes(raw)
        self.w.clear_calls()
        rc, out = self.w.acc("wait-down", X, "--secs", "0")
        self.assertEqual(rc, 1, out)
        self.assertTrue(out.startswith("NOT DOWN AND RELEASED"), out)
        self.assertNotIn("PERMISSIONS OWED", out)
        self.assertEqual(f.read_bytes(), raw)
        self.w.quit()
        for body, warning in ((raw, True),
                              (json.dumps({"post_notifications": {X: True}}).encode(), False),
                              (b"{not json", False)):
            with self.subTest(body=body):
                f.write_bytes(body)
                self.w.clear_calls()
                rc, out = self.w.acc("wait-down", X, "--secs", "1")
                self.assertEqual(rc, 0, out)
                lines = out.splitlines()
                self.assertTrue(lines[0].startswith("DOWN AND RELEASED"), out)
                self.assertEqual(lines[1:], ["PERMISSIONS OWED: 2 (lanternd is down now: run -- "
                                 "python3 tools/device_test.py --restore-permissions)"] if warning
                                 else [])
                self.assertEqual(f.read_bytes(), body)
                self.assertEqual(writes(self.w.calls()), [])
                self.assertNotIn("python3", [c["tool"] for c in self.w.calls()])

    def test_suite_state_invalid_encoding_is_unreadable_private_and_read_only(self):
        f = self.w.home / ".local/state/lantern-device-test/state.json"
        f.parent.mkdir(parents=True)
        raw = b'\xff\xfePRIVATE_STATE_CONTENT\x80'
        f.write_bytes(raw)
        self.w.clear_calls()
        with self.subTest(operation="reader"):
            try:
                got = acc.suite_state()
            except UnicodeError:
                self.fail("invalid state encoding escaped the suite-state reader")
            self.assertEqual(got, (None, "invalid text encoding"))
        for args in (("suite-state",), ("suite-state", "--end")):
            with self.subTest(args=args):
                rc, out = self.w.acc(*args)
                self.assertEqual((rc, out), (1, "SUITE STATE FILE: UNREADABLE (invalid text "
                                 "encoding): the suite's permission and agent items refuse to "
                                 "run with it; don't edit or delete it by hand: show it to the "
                                 "controller\n"))
                self.assertNotIn("PRIVATE_STATE_CONTENT", out)
                self.assertEqual(f.read_bytes(), raw)
        self.assertEqual(self.w.calls(), [])
        self.assertEqual(f.read_bytes(), raw)

    def test_wait_down_invalid_encoding_keeps_success_without_unprovable_debt(self):
        self.w.quit()
        f = self.w.home / ".local/state/lantern-device-test/state.json"
        f.parent.mkdir(parents=True)
        raw = b'\xff\xfePRIVATE_STATE_CONTENT\x80'
        f.write_bytes(raw)
        self.w.clear_calls()
        rc, out = self.w.acc("wait-down", X, "--secs", "1")
        self.assertEqual(rc, 0, out)
        self.assertEqual(len(out.splitlines()), 1, out)
        self.assertTrue(out.startswith("DOWN AND RELEASED"), out)
        self.assertNotIn("PERMISSIONS OWED", out)
        self.assertNotIn("PRIVATE_STATE_CONTENT", out)
        self.assertNotIn("UnicodeDecodeError", out)
        self.assertEqual(f.read_bytes(), raw)
        self.assertEqual(writes(self.w.calls()), [])
        self.assertNotIn("python3", [c["tool"] for c in self.w.calls()])

    def test_mcp_is_not_marked_read_only_as_a_whole(self):
        self.assertNotIn("mcp", acc.READ_ONLY)
        self.assertLessEqual({"a11y", "procs"}, acc.READ_ONLY)
        self.assertEqual(set(acc.MCP_READ_ONLY) - set(acc.MCP_TOOLS), set())
        self.assertNotIn("connect_phone", acc.MCP_TOOLS)
        self.assertNotIn("disconnect_phone", acc.MCP_TOOLS)


# ---- Plan 8b: the five tools through `acc.py mcp` ----------------------------------------------

NOTIFS = [{"key": "0|" + PRIVATE_PKG + "|1|null|10123", "package": PRIVATE_PKG, "user": 0,
           "app": MARKER, "title": MARKER, "text": MARKER + " body", "when": 1},
          {"key": "0|com.android.settings|2|null|1000", "package": "com.android.settings",
           "user": 0, "title": "Lantern test 8b", "text": MARKER, "when": 2}]


class Plan8bTests(unittest.TestCase):
    """`acc.py mcp` for unlock_phone, read_clipboard, write_clipboard, list_notifications and
    open_notification: a result word and fixed counts, never a text, a title or a key."""

    setUp = Plan8aTests.setUp
    mcp, rpc, tools_called, lantern_argvs, assertNoPrivate = (
        Plan8aTests.mcp, Plan8aTests.rpc, Plan8aTests.tools_called, Plan8aTests.lantern_argvs,
        Plan8aTests.assertNoPrivate)

    def test_the_five_tools_are_offered_and_only_list_notifications_is_read_only(self):
        five = {"unlock_phone", "read_clipboard", "write_clipboard", "list_notifications",
                "open_notification"}
        self.assertLessEqual(five, set(acc.MCP_TOOLS))
        self.assertEqual(five & set(acc.MCP_READ_ONLY), {"list_notifications"})
        self.assertNotIn("mcp", acc.READ_ONLY)

    def test_unlock_and_clipboard_wait_longer_than_lantern_mcp_does(self):
        # lantern mcp waits up to 8 + 80 + 5 s for these three; the session's own limit is
        # longer, else a slow Plan 7 attempt reads as TIMEOUT
        ap = acc.parser()
        for tool in ("unlock_phone", "read_clipboard", "write_clipboard"):
            with self.subTest(tool):
                a = ap.parse_args(["mcp", tool, json.dumps({"serial": X})])
                self.assertGreaterEqual(acc.mcp_secs(a), 100)
                self.assertGreaterEqual(acc.MCP_UNLOCK_SECS, 93 + 5)
        for tool in ("list_phones", "list_notifications", "open_notification", "tap"):
            with self.subTest(tool):
                self.assertEqual(acc.mcp_secs(ap.parse_args(["mcp", tool])), acc.MCP_SECS)
        a = ap.parse_args(["mcp", "unlock_phone", "--secs", "1"])
        self.assertEqual(acc.mcp_secs(a), 1)  # an explicit limit stands
        # and the session really gets it
        seen = []
        real = acc.McpSession

        class Spy(real):
            def __init__(s, secs):
                seen.append(secs)
                super().__init__(secs)
        with mock.patch.object(acc, "McpSession", Spy):
            self.assertEqual(self.mcp("unlock_phone", json.dumps({"serial": X}))[0], 0)
            self.assertEqual(self.mcp("list_phones")[0], 0)
        self.assertEqual(seen, [acc.MCP_UNLOCK_SECS, acc.MCP_SECS])

    def test_unlock_phone_prints_each_outcome_and_only_a_fixed_detail(self):
        cases = [({"outcome": "unlocked"}, ["outcome=unlocked", "detail=none"]),
                 ({"outcome": "already_unlocked"}, ["outcome=already_unlocked", "detail=none"]),
                 ({"outcome": "waiting", "detail": "no saved PIN", "note": MARKER},
                  ["outcome=waiting", "detail=no saved PIN"]),
                 ({"outcome": "waiting", "detail": "saved PIN already tried"},
                  ["outcome=waiting", "detail=saved PIN already tried"]),
                 ({"outcome": "waiting", "detail": "busy"}, ["outcome=waiting", "detail=busy"]),
                 ({"outcome": "waiting", "detail": MARKER}, ["outcome=waiting", "detail=?"])]
        for unlock, want in cases:
            with self.subTest(unlock):
                self.w.update(lambda d: d["mcp"].update(unlock=unlock))
                self.w.clear_calls()
                rc, out = self.mcp("unlock_phone", json.dumps({"serial": X}))
                self.assertEqual((rc, out.splitlines()), (0, ["unlock_phone: ok"] + want))
                self.assertNoPrivate(out)
                self.assertEqual(self.tools_called(), ["unlock_phone"])
                self.assertEqual(self.lantern_argvs(), [["status"], ["mcp"]])
        self.w.update(lambda d: d["mcp"].update(unlock={"outcome": MARKER}))
        rc, out = self.mcp("unlock_phone", json.dumps({"serial": X}))
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith("UNKNOWN: unlock_phone: "), out)
        self.assertNoPrivate(out)
        self.assertEqual(set(acc.UNLOCK_DETAILS), {
            "no saved PIN", "saved PIN already tried", "wrong PIN", "unlock not confirmed",
            "lock screen not reached", "lock state unknown", "busy", "unlock failed"})

    def test_read_clipboard_prints_a_count_and_the_mark_never_the_text(self):
        for clip, want in (({"text": MARKER, "sensitive": True},
                            f"chars={len(MARKER)} sensitive=yes"),
                           ({"text": "é" + MARKER, "sensitive": False},
                            f"chars={len(MARKER) + 1} sensitive=no"),
                           ({"text": None, "sensitive": False}, "empty"),
                           ({"text": MARKER, "sensitive": "yes"},
                            f"chars={len(MARKER)} sensitive=?")):
            with self.subTest(clip):
                self.w.update(lambda d: d["mcp"].update(clip=clip))
                rc, out = self.mcp("read_clipboard", json.dumps({"serial": X}))
                self.assertEqual((rc, out.splitlines()), (0, ["read_clipboard: ok", want]))
                self.assertNoPrivate(out)

    def test_write_clipboard_text_comes_from_a_file_and_reaches_only_lantern_mcps_stdin(self):
        text = MARKER + " plain text\nsecond line"
        self.w.dir.mkdir(parents=True, exist_ok=True)
        (self.w.dir / "b2-clip").write_text(text)
        self.w.clear_calls()
        rc, out = self.mcp("write_clipboard", json.dumps({"serial": X}), "--text-file", "b2-clip")
        self.assertEqual((rc, out.splitlines()), (0, ["write_clipboard: ok", "written"]))
        self.assertNoPrivate(out)
        sent = [a for m, t, a in self.rpc() if t == "write_clipboard"]
        self.assertEqual(sent, [{"serial": X, "text": text}])
        for c in self.w.calls():
            if c["tool"] != "mcp-rpc":
                self.assertNotIn(MARKER, json.dumps(c["argv"]), c)
        self.assertEqual(self.lantern_argvs(), [["status"], ["mcp"]])
        # a file of only a trailing newline's worth more: the newline an editor adds is dropped
        (self.w.dir / "b2-clip").write_text(text + "\n")
        self.mcp("write_clipboard", json.dumps({"serial": X}), "--text-file", "b2-clip")
        self.assertEqual([a for m, t, a in self.rpc() if t == "write_clipboard"][-1]["text"], text)
        # an answer that is not `written` is not taken for one
        self.w.update(lambda d: d["mcp"].update(written="maybe"))
        rc, out = self.mcp("write_clipboard", json.dumps({"serial": X}), "--text-file", "b2-clip")
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith("UNKNOWN: write_clipboard: "), out)
        self.assertNoPrivate(out)

    def test_write_clipboard_refusals_start_nothing_and_print_nothing_of_the_text(self):
        self.w.dir.mkdir(parents=True, exist_ok=True)
        (self.w.dir / "b2-clip").write_text(MARKER)
        outside = self.w.root / "outside"
        outside.write_text(MARKER)
        cases = [["write_clipboard", json.dumps({"serial": X, "text": MARKER})],
                 ["write_clipboard", json.dumps({"serial": X, "text": MARKER}), "--text-file",
                  "b2-clip"],
                 ["write_clipboard", json.dumps({"serial": X})],
                 ["write_clipboard", json.dumps({"serial": X}), "--text-file", str(outside)],
                 ["write_clipboard", json.dumps({"serial": X}), "--text-file", "../outside"],
                 ["write_clipboard", json.dumps({"serial": X}), "--text-file", "missing"],
                 ["read_clipboard", json.dumps({"serial": X}), "--text-file", "b2-clip"],
                 ["open_app", json.dumps({"serial": X}), "--text-file", "b2-clip"]]
        self.w.clear_calls()
        for argv in cases:
            with self.subTest(argv[1:]):
                rc, out = self.mcp(*argv)
                self.assertEqual(rc, 2, out)
                self.assertTrue(out.startswith("REFUSED: "), out)
                self.assertNoPrivate(out)
        self.assertNotIn(["mcp"], self.lantern_argvs())

    def test_list_notifications_prints_a_count_never_a_title_text_key_or_package(self):
        self.w.update(lambda d: d["mcp"].update(notifs=NOTIFS))
        self.w.clear_calls()
        rc, out = self.mcp("list_notifications", json.dumps({"serial": X}))
        self.assertEqual((rc, out.splitlines()), (0, ["list_notifications: ok",
                                                      "notifications=2"]))
        self.assertNoPrivate(out)
        self.assertNotIn("Lantern test", out)
        self.assertEqual(writes(self.w.calls()), [])
        self.w.update(lambda d: d["mcp"].update(notifs=[]))
        self.assertEqual(self.mcp("list_notifications", json.dumps({"serial": X}))[1].splitlines(),
                         ["list_notifications: ok", "notifications=0"])

    def test_open_notification_picks_by_title_in_the_same_session_and_prints_the_window(self):
        self.w.update(lambda d: d["mcp"].update(notifs=NOTIFS))
        self.w.dir.mkdir(parents=True, exist_ok=True)
        self.w.clear_calls()
        rc, out = self.mcp("open_notification", json.dumps({"serial": X}), "--notif-title",
                           "Lantern test 8b")
        self.assertEqual((rc, out.splitlines()), (0, ["open_notification: ok",
                                                      "window=7 reused=no"]))
        self.assertNoPrivate(out)
        self.assertNotIn("|", out)  # no key
        rpc = [(t, a) for m, t, a in self.rpc() if m == "tools/call"]
        self.assertEqual(rpc, [("list_notifications", {"serial": X}),
                               ("open_notification", {"serial": X, "key": NOTIFS[1]["key"]})])
        for c in self.w.calls():  # the key names an app: only lantern mcp's stdin carries it
            if c["tool"] != "mcp-rpc":
                self.assertNotIn(PRIVATE_PKG, json.dumps(c["argv"]), c)
        # a window this sheet opened is noted for the restore, as open_app's
        self.assertEqual((self.w.dir / acc.OPENED).read_text().split()[0], "7")
        # the marker's own notification: picked, and nothing of it printed
        self.w.update(lambda d: d["mcp"].update(notif_reused=True, open_win=3))
        rc, out = self.mcp("open_notification", json.dumps({"serial": X}), "--notif-title", MARKER)
        self.assertEqual((rc, out.splitlines()), (0, ["open_notification: ok",
                                                      "window=3 reused=yes"]))
        self.assertEqual(len((self.w.dir / acc.OPENED).read_text().splitlines()), 1)

    def test_open_notification_without_one_match_opens_nothing(self):
        self.w.update(lambda d: d["mcp"].update(notifs=NOTIFS + [dict(NOTIFS[1], key="k3")]))
        for title, want in (("Batt", "NO NOTIFICATION: no listed notification has that title; "
                                     "nothing opened"),
                            ("Lantern test 8b", "NO NOTIFICATION: 2 listed notifications have "
                                                "that title; nothing opened")):
            with self.subTest(title):
                self.w.clear_calls()
                rc, out = self.mcp("open_notification", json.dumps({"serial": X}),
                                   "--notif-title", title)
                self.assertEqual((rc, out.strip()), (1, want))
                self.assertEqual(self.tools_called(), ["list_notifications"])
        self.w.update(lambda d: d["mcp"].update(errors={"list_notifications": {
            "error": "notifs_off", "message": MARKER}}))
        rc, out = self.mcp("open_notification", json.dumps({"serial": X}), "--notif-title", "x")
        self.assertEqual((rc, out.strip()),
                         (1, "NO NOTIFICATION: list_notifications: notifs_off; nothing opened"))
        self.w.update(lambda d: d["mcp"].pop("errors"))
        self.w.clear_calls()
        for argv in (["open_notification", json.dumps({"serial": X, "key": "k3"})],
                     ["open_notification", json.dumps({"serial": X, "key": "k3"}),
                      "--notif-title", "Lantern test 8b"],
                     ["open_notification", json.dumps({"serial": X})],
                     ["open_notification", json.dumps({"serial": X}), "--notif-title", ""],
                     ["list_notifications", json.dumps({"serial": X}), "--notif-title", "x"]):
            with self.subTest(argv):
                rc, out = self.mcp(*argv)
                self.assertEqual(rc, 2, out)
                self.assertTrue(out.startswith("REFUSED: "), out)
        self.assertNotIn(["mcp"], self.lantern_argvs())

    def test_an_error_result_is_printed_as_its_code_only(self):
        for tool, err, want in (
                ("read_clipboard", {"error": "locked", "message":
                                    "phone locked; unlock attempted: waiting (no saved PIN)"},
                 "read_clipboard: locked"),
                ("write_clipboard", {"error": "stale", "message": MARKER, "retry_ms": 500},
                 "write_clipboard: stale (retry_ms 500)"),
                ("write_clipboard", {"error": "user_active", "message": MARKER,
                                     "retry_ms": 2100}, "write_clipboard: user_active "
                                                        "(retry_ms 2100)"),
                ("unlock_phone", {"error": "unlock_unavailable", "message": MARKER},
                 "unlock_phone: unlock_unavailable"),
                ("list_notifications", {"error": "notifs_unavailable", "message": MARKER},
                 "list_notifications: notifs_unavailable"),
                ("read_clipboard", {"error": MARKER}, "read_clipboard: ?")):
            with self.subTest(tool=tool, err=err["error"]):
                self.w.dir.mkdir(parents=True, exist_ok=True)
                (self.w.dir / "t").write_text("x")
                self.w.update(lambda d: d["mcp"].update(errors={tool: err}))
                extra = ["--text-file", "t"] if tool == "write_clipboard" else []
                rc, out = self.mcp(tool, json.dumps({"serial": X}), *extra)
                self.assertEqual((rc, out.strip()), (1, want))
                self.assertNoPrivate(out)
                self.assertNotIn("phone locked", out)
        self.w.update(lambda d: d["mcp"].pop("errors"))

    def test_an_answer_of_the_wrong_shape_is_unknown(self):
        self.w.update(lambda d: d["mcp"].update(clip={"sensitive": False}))  # no text key
        rc, out = self.mcp("read_clipboard", json.dumps({"serial": X}))
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith("UNKNOWN: read_clipboard: "), out)
        self.w.update(lambda d: d["mcp"].update(clip={"text": 5, "sensitive": False}))
        rc, out = self.mcp("read_clipboard", json.dumps({"serial": X}))
        self.assertEqual(rc, 2, out)

    def test_the_five_tools_refuse_a_phone_that_is_not_ready(self):
        self.w.clear_calls()
        for tool in ("unlock_phone", "read_clipboard", "list_notifications"):
            with self.subTest(tool):
                rc, out = self.mcp(tool, json.dumps({"serial": M}))
                self.assertEqual(rc, 2, out)
                self.assertTrue(out.startswith(f"ABSENT: {M} is waiting"), out)
        self.assertNotIn(["mcp"], self.lantern_argvs())


class PhoneLockTests(unittest.TestCase):
    """`phone-lock <serial> [--wait-locked S]`: the (current) user's deviceLocked from `dumpsys
    trust`, read only (Plan 8b's B4 locks the Motorola and waits for the lock)."""

    def setUp(self):
        self.w = mcp_world()
        self.addCleanup(self.w.__exit__, None, None, None)

    def test_each_word_from_the_current_users_line_only(self):
        for trust, rc, word in (("locked", 0, "PHONE LOCKED"), ("unlocked", 0, "PHONE UNLOCKED"),
                                ("none", 2, "PHONE LOCK UNKNOWN"),
                                ("fails", 2, "PHONE LOCK UNKNOWN")):
            with self.subTest(trust):
                self.w.update(lambda d: d["phones"][X].update(trust=trust))
                self.w.clear_calls()
                rc2, out = self.w.acc("phone-lock", X)
                self.assertEqual(rc2, rc, out)
                self.assertTrue(out.startswith(f"{X} {word}"), out)
                self.assertNotIn("Traceback", out)
                adb = [c["argv"] for c in self.w.calls() if c["tool"] == "adb"]
                self.assertEqual(adb, [["-s", X, "shell", f"dumpsys trust && echo {acc.END}"]])
                self.assertEqual(writes(self.w.calls()), [])
        self.w.update(lambda d: d.update(adb_broken=True))
        rc, out = self.w.acc("phone-lock", X)
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith(f"{X} PHONE LOCK UNKNOWN"), out)
        self.assertIn("phone-lock", acc.READ_ONLY)

    def test_wait_locked_polls_until_the_lock_and_says_when_it_never_comes(self):
        self.w.update(lambda d: d["phones"][X].update(
            trust_seq=["unlocked", "fails", "unlocked", "locked"]))
        rc, out = self.w.acc("phone-lock", X, "--wait-locked", "5")
        self.assertEqual(rc, 0, out)
        self.assertTrue(out.startswith(f"{X} PHONE LOCKED after "), out)
        self.w.update(lambda d: d["phones"][X].update(trust="unlocked", trust_seq=[]))
        rc, out = self.w.acc("phone-lock", X, "--wait-locked", "0.05")
        self.assertEqual(rc, 1, out)
        self.assertTrue(out.startswith(f"{X} NOT LOCKED after 0 s (last read: PHONE UNLOCKED)"),
                        out)
        self.assertEqual(writes(self.w.calls()), [])

    def test_wait_locked_never_counts_an_unknown_read_as_locked(self):
        self.w.update(lambda d: d["phones"][X].update(trust="unlocked",
                                                       trust_seq=["fails", "none", "two_current"]))
        rc, out = self.w.acc("phone-lock", X, "--wait-locked", "0.3")
        self.assertEqual(rc, 1, out)
        self.assertTrue(out.startswith(f"{X} NOT LOCKED after "), out)

    def test_two_current_user_lines_are_unknown_not_the_first(self):
        self.w.update(lambda d: d["phones"][X].update(trust="two_current"))
        rc, out = self.w.acc("phone-lock", X)
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith(f"{X} PHONE LOCK UNKNOWN (2 current-user"), out)

    def test_record_once_then_compare_with_the_found_state(self):
        rc, out = self.w.acc("phone-lock", X, "--compare")
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith(f"UNKNOWN: {X}: nothing recorded"), out)
        self.w.update(lambda d: d["phones"][X].update(trust="fails"))
        rc, out = self.w.acc("phone-lock", X, "--record")
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith(f"NOT RECORDED: {X}: PHONE LOCK UNKNOWN"), out)
        self.w.update(lambda d: d["phones"][X].update(trust="locked"))
        rc, out = self.w.acc("phone-lock", X, "--record")
        self.assertEqual((rc, out.strip()), (0, f"RECORDED: {X} PHONE LOCKED"))
        rc, out = self.w.acc("phone-lock", X, "--record")  # never overwritten
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith("REFUSED: "), out)
        rc, out = self.w.acc("phone-lock", X, "--compare")
        self.assertEqual((rc, out.strip()), (0, f"{X} AS FOUND: PHONE LOCKED"))
        self.w.update(lambda d: d["phones"][X].update(trust="unlocked"))
        rc, out = self.w.acc("phone-lock", X, "--compare")
        self.assertEqual((rc, out.strip()),
                         (1, f"{X} DIFFERS: found PHONE LOCKED, now PHONE UNLOCKED"))
        self.w.update(lambda d: d["phones"][X].update(trust="fails"))
        rc, out = self.w.acc("phone-lock", X, "--compare")
        self.assertEqual(rc, 2, out)
        self.assertTrue(out.startswith(f"{X} NOT COMPARED: PHONE LOCK UNKNOWN"), out)
        with contextlib.redirect_stderr(io.StringIO()):
            for argv in (["--record", "--compare"], ["--record", "--wait-locked", "1"]):
                rc, out = self.w.acc("phone-lock", X, *argv)
                self.assertEqual(rc, 2, out)
        self.assertEqual(writes(self.w.calls()), [])


PREFIX8 = "python3 tools/acc.py --dir ~/lantern-acceptance-8a "


def plan8a_sheet():
    text = (HERE.parent / "docs/HANDOFF.md").read_text()
    return text[text.index("### Plan 8a device acceptance"):
                text.index("### Plan 7 device acceptance")]


def plan8a_blocks(sheet):
    return [b for b in re.findall(r"```sh\n(.*?)```", sheet, re.S)]


def plan8a_steps(sheet):
    """{"R0": text, "R1": text, "R1b": …} of the sheet's numbered steps."""
    parts = re.split(r"(?m)^(R\d+[a-z]?)\. ", sheet)
    return {parts[i]: parts[i + 1] for i in range(1, len(parts), 2)}


def plan8a_argv(line):
    """The acc.py argument vector of a sheet line, with the step's placeholders filled."""
    import shlex
    cmd = line.strip()[len(PREFIX8):].split(" | tee ")[0]
    for k, v in (("<W>", "3"), ("<A>", "3"), ("<B>", "4"), ("<P>", "555")):
        cmd = cmd.replace(k, v)
    return shlex.split(cmd)


def background_calls(line):
    """The acc.py argument vectors inside one of the sheet's `sh -c '…'` lines (R6d, R7)."""
    import shlex
    out = []
    for part in re.findall(r"\$A ((?:mcp|locked)[^>|]*)>", line.replace("<A>", "3")):
        part = part.replace("$W", "3")
        out.append([x.replace('\\"', '"') for x in shlex.split(part)])
    return out


class Plan8aSheetTests(unittest.TestCase):
    """The Plan 8a run sheet in HANDOFF (§9 of the acceptance rules) and its runs in the fake
    world."""

    def test_where_things_stand_says_what_the_earlier_acceptances_are(self):
        full = (HERE.parent / "docs/HANDOFF.md").read_text()
        text = " ".join(full.split())
        # Plan 8a's own lines: its bullet in "Where things stand" and its sheet (Plan 8b's block
        # has placeholders of its own, filled after its final review)
        plan8a_text = " ".join((full[full.index("- **Plan 8a** (`docs/superpowers/plans/2026-11-23"):
                                     full.index("- The git remote is")] + plan8a_sheet()).split())
        line = ("Plans 5, 6 and 7: device acceptance under way (25 Nov); results are recorded on "
                "their own branches; merge order 5, 6, 7, then 8a")
        self.assertIn(line, text)
        self.assertIn(line, " ".join(plan8a_sheet().split()))
        # The controller filled the test counts after the final review: no placeholder is left.
        for name in ("<CARGO_COUNT>", "<HELPER_COUNT>", "<COMPANION_COUNT>", "<DEVICE_TEST_RAN>",
                     "<ACC_RAN>"):
            self.assertNotIn(name, plan8a_text)
        self.assertIn("938 passed, 0 failed, 1 ignored", text)
        self.assertIn("Known minor issues", text)
        # The final fix wave: the minors list is the one after the final review, and the Plan
        # 5 + 6 status lines carried over from plan7 are dated (ruling D2).
        self.assertIn("Plan 8a (after the final review", text)
        self.assertNotIn("Plan 8a (before the final review", text)
        self.assertIn("are as of 23 Nov; today's acceptance records its results on its own "
                      "branches", text)

    def test_every_acc_command_in_the_plan8a_sheet_parses(self):
        sheet = plan8a_sheet()
        lines = [l.strip() for b in plan8a_blocks(sheet) for l in b.splitlines() if l.strip()]
        acc_lines = [l for l in lines if l.startswith(PREFIX8)]
        self.assertGreater(len(acc_lines), 100)
        ap = acc.parser()
        for l in acc_lines:
            argv = plan8a_argv(l)
            with contextlib.redirect_stderr(io.StringIO()):
                try:
                    a = ap.parse_args(argv)
                except SystemExit:
                    self.fail(f"the sheet's `{l}` does not parse")
            if argv[0] == "mcp":
                self.assertIn(a.tool, acc.MCP_TOOLS, l)
                if a.json:
                    self.assertIsInstance(json.loads(a.json), dict, l)
                if a.element_text is not None:  # Settings' top page or a button label only
                    self.assertIn(a.element_text, ("Battery", "Cancel"), l)
        # the other lines: the timed gaps, R6d's and R7's background commands, reading their
        # files and passA8a.log's result lines, deleting his package file
        others = [l for l in lines if not l.startswith(PREFIX8)]
        kinds = {}
        for l in others:
            kind = ("sleep" if re.fullmatch(r"sleep [0-9]", l) else
                    "sh" if l.startswith("sh -c 'A=\"python3 tools/acc.py --dir "
                                         "$HOME/lantern-acceptance-8a\"; ") else
                    l)
            kinds[kind] = kinds.get(kind, 0) + 1
        self.assertEqual(kinds.pop("sh"), 2, others)  # R6d, R7
        self.assertEqual(kinds.pop("sleep"), 7)  # R1b's two batches (5 each), R1b's kill, R3
        self.assertEqual(kinds, {
            "cat ~/lantern-acceptance-8a/r6d.txt": 1, "cat ~/lantern-acceptance-8a/r7.txt": 1,
            "rm -f ~/lantern-acceptance-8a/r2-package": 1,
            "grep -E '^(PASS|FAIL|SKIP) [0-9]|^[0-9]+/[0-9]+ PASS|holder running' "
            "~/lantern-acceptance-8a/passA8a.log": 1})
        sh = [l for l in others if l.startswith("sh -c")]
        for l in sh:  # R6d's and R7's acc calls parse too
            calls = background_calls(l)
            self.assertGreater(len(calls), 0, l)
            for argv in calls:
                with contextlib.redirect_stderr(io.StringIO()):
                    a = ap.parse_args(argv)
                if argv[0] == "mcp" and a.element_text is not None:
                    self.assertIn(a.element_text, ("Battery", "Cancel"), l)
        r7 = [c for c in background_calls(sh[1]) if c]
        # R7: the lock is awaited first, then every call is between two lock reads
        self.assertEqual(r7[0], ["locked", "--wait", "300"])
        kinds = ["L" if c[0] == "locked" else "C" for c in r7[1:]]
        self.assertEqual("".join(kinds), "LCLCLCLCL")
        self.assertIn("|| exit 0", sh[1])

    def test_the_sheet_reaches_phones_only_through_the_tool(self):
        # The one `--manual` run allowed: item 50 by hand (its only person step is his click on
        # his own window; fix 7 round 1), which selects no other manual item.
        sheet = plan8a_sheet().replace("--only 50 --manual", "--only 50")
        for word in ("journalctl", ".hermes", "adb logcat", "uiautomator dump", "secret-tool",
                     "kwallet", "busctl", "adb reconnect", "kill-server", "settings put",
                     "lantern connect", "--manual", "~/lantern-acceptance/"):
            self.assertNotIn(word, sheet, word)
        for b in plan8a_blocks(sheet):
            for l in b.splitlines():
                if re.search(r"\badb\b", l):
                    self.assertIn(PREFIX8 + "run ", l)
                self.assertNotRegex(l, r"\bkill\b(?!-holder)")  # kills only through kill-holder
        serials = {s for s in re.findall(r"\b[A-Z0-9]{10}\b", sheet)
                   if re.search(r"\d", s) and re.search(r"[A-Z]", s)}
        self.assertEqual(serials, {M})
        self.assertNotIn("--package-file", " ".join(
            l for l in sheet.splitlines() if "cat " in l and "r2-package" in l))

    def test_every_step_starts_with_attached_and_closes_what_it_opens(self):
        steps = plan8a_steps(plan8a_sheet())
        self.assertEqual(sorted(steps, key=lambda k: (int(re.sub(r"\D", "", k)), k)),
                         ["R0", "R1", "R1b", "R2", "R3", "R4", "R5", "R6", "R6b", "R6c", "R6d",
                          "R7", "R8", "R9", "R10"])
        for name, text in steps.items():
            cmds = [l.strip() for b in plan8a_blocks(text) for l in b.splitlines()
                    if l.strip()]
            with self.subTest(name):
                if name in ("R0", "R9", "R10"):
                    continue
                self.assertTrue(cmds[0].startswith(PREFIX8 + "attached "), cmds[0])
                opened = sum(" mcp open_app " in c for c in cmds)
                closed = sum(" mcp close_window " in c for c in cmds)
                self.assertEqual(opened, closed, name)
                if " test-screen 20e9318 on" in " ".join(cmds):
                    self.assertTrue(cmds[-1].endswith("test-screen 20e9318 off"), name)
        box = " ".join(plan8a_sheet().split()).replace(" > ", " ")
        box = box[box.index("**If you stop before the end**"):box.index("R0. **Tell")]
        for words in ("`kill-holder 20e9318`", "`windows-new r1`", "close_window",
                      "(opened by this sheet)", "test-screen 20e9318 off", "Then R10",
                      "background command"):
            self.assertIn(words, box)

    def test_the_sheet_states_its_costs_and_rules(self):
        sheet = " ".join(plan8a_sheet().split()).replace(" > ", " ")
        for words in ("PIN attempts, per path: none planned", "nothing touches either clipboard",
                      "~/lantern-acceptance-8a", "after the Plan 7 sheet",
                      "`tests/mcp.rs` `end_to_end_tree_tap_by_element`",
                      "skip that phone's part of the step", "`T1 − T0` and `T2 − T1` both 4 or "
                      "more", "times the \"within 3 s\"", "long_press: user_active",
                      "Plan 8c is written", "keep the refusal", "r6 one two",
                      "This sheet never reads or writes `~/lantern-acceptance`",
                      "the Plan 5 + 6 sheet's 9c",
                      # Task 6's fix rounds: his hands off during the items, a holder a killed
                      # run left ended only with his OK, item 49's holder pid checked
                      "please don't open Settings or Lantern's test screen on the Xiaomi by hand",
                      "item 49 refuses to start while any `uiautomator` runs on the phone",
                      "only when he says no, end it by the pid `procs` printed",
                      "Item 49's holder pid", "records `item 49: SAME PID`",
                      "'echo holder pid $$; exec uiautomator events >/dev/null 2>&1'",
                      # review R: I1 the holder's own pid, I2 the lock recorded, M3, M4, M5
                      "this sheet only ever kills `N`",
                      "a call counts only when the `locked` lines right before and right after "
                      "it both read `LOCKED`", "`windows-new r7` lists R7's window even when the "
                      "open's answer was lost", "\"cannot judge (an accessibility service is "
                      "on)\"", "R3's Motorola part comes right after it",
                      "before you open it, note what it is set to now",
                      # S-N4, W4, F2, D2, F1, S1/D1
                      "is not a pass", "switch that service off on the Xiaomi",
                      "`suite-state`", "`UNREADABLE`: stop and show the controller",
                      "accelerometer_rotation", "user_rotation", "the sheet never writes it",
                      "expect `screenshot: timeout` there, not a hang",
                      "while his button is down lanternd keeps the phone busy",
                      "his first character or two after the press may be lost"):
            self.assertIn(words, sheet)
        steps = plan8a_steps(plan8a_sheet())
        r0 = " ".join(steps["R0"].split()).replace(" > ", " ")
        for words in ("open and close on your desktop", "No other project's UI test",
                      "`accessibility_enabled`", "screen-rotation settings",
                      "Nothing is typed into your apps"):
            self.assertIn(words, r0)
        # the records come first, the state file is read before the first suite run, and the
        # window list is saved after the last restart (R1's install and suite runs)
        r1 = [l.strip()[len(PREFIX8):] for b in plan8a_blocks(steps["R1"])
              for l in b.splitlines() if l.strip().startswith(PREFIX8)]
        self.assertLess(r1.index("a11y 20e9318 --record"), r1.index(
            "run --log install8a.log -- python3 tools/build.py install"))
        self.assertLess(r1.index("suite-state"), r1.index(
            "run --log passA8a.log -- python3 -u tools/device_test.py --only 44 45 46 47 49"))
        self.assertEqual(r1[-1], "windows-save r1")

    # The sheet end to end in the fake world. Capitals are Sahaj's (or the background) acts.
    def run_8a(self, w):
        log = []
        wins = {}

        def acc_(*argv):
            rc, out = w.acc(*argv)
            log.append((" ".join(argv), rc, out))
            m = re.search(r"^window (\d+) reused=false$", out, re.M)
            if argv[0] == "mcp" and argv[1] == "open_app" and m:
                wins["last"] = int(m.group(1))
            return rc, out

        def mcp(tool, **kw):
            extra = kw.pop("extra", [])
            return acc_("mcp", tool, json.dumps(kw), *extra)

        def settle_x():
            acc_("settle", X, "ready")

        def lock(state):  # Sahaj locks or unlocks the PC
            w.update(lambda d: d.update(sessions=[{"id": "2", "User": str(os.getuid()),
                                                   "Type": "wayland", "LockedHint": state}]))

        # R1
        acc_("attached", X), acc_("attached", M)
        acc_("record-pc"), acc_("record", X), acc_("record", M)
        for s in (X, M):
            acc_("procs", s)
        for s in (X, M):
            acc_("a11y", s, "--record")
        acc_("suite-state")
        acc_("run", "--log", "install8a.log", "--", "python3", "tools/build.py", "install")
        acc_("phones")
        acc_("run", "--log", "passA8a.log", "--", "python3", "-u", "tools/device_test.py",
             "--only", "44", "45", "46", "47", "49")
        settle_x()
        acc_("run", "--log", "item48.log", "--", "python3", "-u", "tools/device_test.py",
             "--only", "48", "50")
        settle_x()
        acc_("a11y", X, "--compare")
        acc_("windows-save", "r1")
        # R1b
        acc_("attached", X)
        mcp("open_app", serial=X, package="com.android.settings")
        W = wins["last"]
        acc_("a11y", X, "--compare"), acc_("procs", X)
        (w.dir / "holder.log").write_text("holder pid 555\n")  # HOLDER_START (its own shell)
        w.update(lambda d: d["phones"][X].update(uia_pids=[555]))
        w.update(lambda d: d["mcp"].update(errors={"read_tree": {"error": "ui_in_use"}}))
        acc_("holder", X)
        for _ in range(2):
            for _ in range(5):
                self.assertEqual(mcp("read_tree", window=W)[1].strip(), "read_tree: ui_in_use")
            acc_("procs", X)
        w.update(lambda d: d["mcp"].pop("errors"))  # the reads work once the holder is gone
        acc_("kill-holder", X)
        self.assertEqual([c["argv"] for c in w.calls() if c["tool"] == "phone:kill"],
                         [["555"]])  # its own printed pid, nothing else
        acc_("a11y", X, "--compare"), acc_("procs", X)
        mcp("read_tree", window=W), mcp("close_window", window=W)
        # R2
        acc_("attached", M)
        rc, out = acc_("phones")
        if f"{M} ready" not in out and not re.search(rf"{M}\s.*ready", out):
            acc_("connect", M)
        (w.dir / "r2-package").write_text(PRIVATE_PKG + ".work\n")  # PKGFILE
        mcp("list_apps", serial=M)
        acc_("mcp", "open_app", json.dumps({"serial": M, "user": 10}), "--package-file",
             "r2-package")
        W = wins["last"]
        mcp("read_tree", window=W), mcp("close_window", window=W)
        # R3 on both phones
        for s in (X, M):
            acc_("attached", s), acc_("a11y", s, "--compare")
            mcp("open_app", serial=s, package="com.android.settings")
            W = wins["last"]
            mcp("read_tree", window=W), acc_("a11y", s), acc_("a11y", s, "--compare")
            mcp("close_window", window=W)
        # R5, R6, R6b, R6c, R6d, R7, R8 (R4 only with screen_off)
        acc_("attached", X)
        mcp("open_app", serial=X, package="com.android.settings")
        W = wins["last"]
        mcp("read_tree", window=W), acc_("mcp", "list_windows")
        acc_("mcp", "tap", json.dumps({"window": W}), "--element-text", "Battery")
        mcp("press_key", window=W, key="back"), mcp("close_window", window=W)
        for step, text in (("R6", "r6 one two"), ("R6c", "r6c one two")):
            acc_("attached", X), settle_x(), acc_("test-screen", X, "on")
            mcp("open_app", serial=X, package="com.android.settings")
            A = wins["last"]
            mcp("open_app", serial=X, package="dev.lantern.companion")
            B = wins["last"]
            if step == "R6":
                acc_("mcp", "tap", json.dumps({"window": A}), "--element-text", "Battery")
            else:
                w.update(lambda d: d["mcp"].update(errors={"long_press": {
                    "error": "user_active", "message": "x", "retry_ms": 1500}}))  # HIS TYPING
                acc_("mcp", "long_press", json.dumps({"window": A, "ms": 5000}),
                     "--element-text", "Battery")
                w.update(lambda d: d["mcp"].pop("errors"))
            w.update(lambda d, t=text: d["phones"][X].update(test_lines=["text=" + t]))
            acc_("test-text", X, text)
            mcp("close_window", window=A), mcp("close_window", window=B)
            acc_("test-screen", X, "off")
        acc_("attached", X)
        mcp("open_app", serial=X, package="com.android.settings")
        W = wins["last"]
        w.update(lambda d: d["mcp"].update(errors={"long_press": {
            "error": "user_active", "message": "x", "retry_ms": 1500}}))  # HIS SCROLL
        acc_("mcp", "long_press", json.dumps({"window": W, "ms": 5000}), "--element-text",
             "Battery")
        w.update(lambda d: d["mcp"].pop("errors"))
        acc_("mcp", "tap", json.dumps({"window": W}), "--element-text", "Battery")
        mcp("press_key", window=W, key="back"), mcp("close_window", window=W)
        acc_("attached", X), settle_x(), acc_("test-screen", X, "on")  # R6d
        mcp("open_app", serial=X, package="com.android.settings")
        A = wins["last"]
        mcp("open_app", serial=X, package="dev.lantern.companion")
        B = wins["last"]
        acc_("mcp", "scroll", json.dumps({"window": A, "dy": 0}), "--element-text", "Battery")
        mcp("close_window", window=A), mcp("close_window", window=B)
        acc_("test-screen", X, "off")
        acc_("attached", X), acc_("windows-save", "r7")  # R7
        lock("yes")  # HE LOCKS
        acc_("locked", "--wait", "5"), acc_("locked")
        w.update(lambda d: d["mcp"].update(errors={"open_app": {"error": "timeout"}}))
        mcp("open_app", serial=X, package="com.android.settings")  # its answer is lost
        w.update(lambda d: (d["mcp"].pop("errors"), d["mcp"]["windows"].append(
            {"win": 40, "serial": X, "pkg": "com.android.settings", "user": 0, "label": None,
             "w": 720, "h": 1440, "opened": True})))
        acc_("locked")
        lock("no")  # HE UNLOCKS
        rc, out = acc_("windows-new", "r7")
        for lost in re.findall(rf"^  window (\d+) {X} user 0 com\.android\.settings ", out, re.M):
            mcp("close_window", window=int(lost))
        acc_("attached", X)  # R8
        mcp("open_app", serial=X, package="com.android.settings")
        W = wins["last"]
        acc_("mcp", "tap", json.dumps({"window": W}), "--element-text", "Cancel")
        mcp("close_window", window=W)
        # R10
        acc_("env"), acc_("windows-new", "r1"), acc_("test-screen", X, "off")
        acc_("holder", X), acc_("procs", X), acc_("procs", M)
        w.clear_calls()
        acc_("restore-flags")
        w.quit()
        acc_("wait-down", X, M), acc_("flags"), acc_("same3", X), acc_("same3", M)
        r10_a11y = {s: acc_("a11y", s, "--compare") for s in (X, M)}
        acc_("toml")
        acc_("run", "--", "systemctl", "--user", "start", "lanternd")
        acc_("reconnect"), acc_("choices"), acc_("unit")
        return log, r10_a11y

    def check_8a(self, w, log, r10_a11y):
        last = {}
        for cmd, rc, out in log:
            last[cmd] = (rc, out)
            self.assertNotIn("Traceback", out)
            self.assertNotIn(PRIVATE_PKG, out)
            if cmd.startswith("mcp"):
                self.assertNotIn("UNKNOWN", out, cmd)
                self.assertNotIn("ABSENT", out, cmd)
                self.assertNotIn("NO WINDOW", out, cmd)
                self.assertNotIn("NO ELEMENT", out, cmd)
        self.assertEqual(last["choices"][0], 0, last["choices"][1])
        self.assertEqual(last["unit"][0], 0, last["unit"][1])
        for s, (rc, out) in r10_a11y.items():
            self.assertEqual(rc, 0, out)
            self.assertIn(f"{s} SAME AS RECORDED", out)
        self.assertEqual(last["suite-state"][0], 0, last["suite-state"][1])
        self.assertIn(f"{X} HOLDER PID 555: SAME PID", " ".join(
            o for c, r, o in log if c == f"holder {X}"))
        self.assertIn(f"{X} KILLED HOLDER PID 555", last[f"kill-holder {X}"][1])
        self.assertTrue(last["windows-new r1"][1].startswith("NO NEW WINDOWS since r1"),
                        last["windows-new r1"][1])
        r7 = last["windows-new r7"][1]
        self.assertIn(f"  window 40 {X} user 0 com.android.settings", r7)
        self.assertIn("(not opened by this sheet)", r7)
        self.assertTrue(last["locked --wait 5"][1].split()[1] == "LOCKED")
        self.assertEqual(last[f"test-text {X} r6 one two"][0], 0)
        self.assertEqual(last[f"test-text {X} r6c one two"][0], 0)
        self.assertIn("long_press: user_active", " ".join(o for c, r, o in log
                                                         if c.startswith("mcp long_press")))
        self.assertEqual([c for c, r, o in log if "ui_in_use" in o].__len__(), 10)
        self.assertIn(f"{X} uiautomator: NONE", last[f"procs {X}"][1])
        self.assertFalse(w.phone(X).get("test_screen"))
        self.assertEqual([x["win"] for x in w.load()["mcp"]["windows"]], [])
        return last

    def test_the_plan8a_sheet_xiaomi_waiting_motorola_live_ends_as_found(self):
        with World(two_phones()) as w:
            w.record(M, live=True)
            w.record(X)
            w.fake("start", M)
            w.update(lambda d: (d.update(mcp={"windows": [], "tree": TREE, "png": PNG64,
                                              "track": True}),
                                [d["phones"][s]["settings"].update(
                                    {"secure/accessibility_enabled": "0",
                                     "system/accelerometer_rotation": "1",
                                     "system/user_rotation": "0"}) for s in (X, M)]))
            last = self.check_8a(w, *self.run_8a(w))
            self.assertIn(f"{X}: AS FOUND: step 1 waiting", last["choices"][1])
            self.assertIn(f"{M}: AS FOUND: step 1 live", last["choices"][1])
            restore = [c["argv"] for c in w.calls() if c["tool"] == "lantern"]
            self.assertNotIn(["connect", X], restore)

    def test_the_plan8a_sheet_xiaomi_live_motorola_off_ends_as_found(self):
        with World(two_phones()) as w:
            w.record(X, live=True)
            w.fake("start", X)
            w.record(M, off=True)
            w.update(lambda d: (d.update(mcp={"windows": [], "tree": TREE, "png": PNG64,
                                              "track": True}),
                                [d["phones"][s]["settings"].update(
                                    {"secure/accessibility_enabled": "0",
                                     "system/accelerometer_rotation": "0",
                                     "system/user_rotation": "1"}) for s in (X, M)]))
            last = self.check_8a(w, *self.run_8a(w))
            self.assertIn(f"{X}: AS FOUND: step 1 live", last["choices"][1])
            self.assertIn(f"{M}: AS FOUND: step 1 off", last["choices"][1])
            self.assertIn(f"{M}: SET OFF", last["restore-flags"][1])


PREFIX8B = "python3 tools/acc.py --dir ~/lantern-acceptance-8b "


def plan8b_sheet():
    text = (HERE.parent / "docs/HANDOFF.md").read_text()
    return text[text.index("### Plan 8b device acceptance"):
                text.index("### Plan 8a device acceptance")]


def plan8b_steps(sheet):
    """{"B0": text, …, "B5": text} of the Plan 8b sheet's numbered steps."""
    parts = re.split(r"(?m)^(B\d)\. ", sheet)
    return {parts[i]: parts[i + 1] for i in range(1, len(parts), 2)}


def plan8b_lines(text):
    """The sheet's command lines, in order, from its ```sh blocks."""
    return [l.strip() for b in plan8a_blocks(text) for l in b.splitlines() if l.strip()]


def plan8b_argv(line):
    import shlex
    return shlex.split(line[len(PREFIX8B):])


class Plan8bSheetTests(unittest.TestCase):
    """The Plan 8b run sheet in HANDOFF (§9 of the acceptance rules) and its runs in the fake
    world."""

    def test_where_things_stand_and_the_placeholders(self):
        text = " ".join((HERE.parent / "docs/HANDOFF.md").read_text().split())
        for words in ("Plan 8a** was accepted and merged to local `main` (`87903fb`, 27 Nov), "
                      "**except its run-sheet step R7**",
                      "**Built on branch `plan8b-mcp`**", "**device acceptance passed on 28 Nov**",
                      "### Plan 8b device acceptance (passed 28 Nov)",
                      "--restore-permissions` (item 52 grants the Xiaomi's `POST_NOTIFICATIONS`;",
                      "## Plan 8b decisions (Sahaj may override)",
                      "- **All of Plan 8b on a device**", "- **Plan 8b (deferred after the final"):
            self.assertIn(words, text)
        # Fix round 2 (F2-R3, F2-R4): every placeholder filled, none of that shape left
        self.assertEqual(re.findall(r"<[A-Z0-9_-]+[_-](?:COUNT|MINORS)>", text), [])
        for words in ("`cargo test --workspace --offline` 1060 passed, 0 failed, 1 ignored",
                      "host-JVM 449", "`tools/test_device_test.py` 291",
                      "- **Plan 8b (deferred after the final review"):
            self.assertIn(words, text)
        self.assertRegex(text, r"`tools/test_acc.py` \d{3} \(")
        for item in ("W-m1", "W-m2", "F2", "F3", "F4", "F6", "RR-1", "m-PC1", "m-PC2", "m-PC3",
                     "T3-R1", "M3", "Task 1 m2", "`PhoneClipboard`'s listener-read and PC-write"):
            self.assertIn(f"({item})" if not item.startswith("`") else item, text)
        self.assertIn("Klipper's history keeps a leaked", text)

    def test_every_command_of_the_sheet_parses_and_uses_its_own_directory(self):
        lines = plan8b_lines(plan8b_sheet())
        acc_lines = [l for l in lines if l.startswith("python3 tools/acc.py")]
        self.assertGreater(len(acc_lines), 60)
        ap = acc.parser()
        tools = set()
        for l in acc_lines:
            self.assertTrue(l.startswith(PREFIX8B), l)
            argv = plan8b_argv(l)
            with contextlib.redirect_stderr(io.StringIO()):
                try:
                    a = ap.parse_args(argv)
                except SystemExit:
                    self.fail(f"the sheet's `{l}` does not parse")
            if argv[0] == "mcp":
                tools.add(a.tool)
                self.assertIn(a.tool, acc.MCP_TOOLS, l)
                self.assertIsInstance(json.loads(a.json), dict, l)
                self.assertNotIn("text", json.loads(a.json), l)  # never a text in argv
                if a.tool in acc.MCP_UNLOCK_WAIT:
                    self.assertGreaterEqual(acc.mcp_secs(a), 100, l)
                if a.tool == "write_clipboard":
                    self.assertIsNotNone(a.text_file, l)
        self.assertLessEqual({"unlock_phone", "read_clipboard", "write_clipboard"}, tools)
        others = [l for l in lines if not l.startswith("python3 tools/acc.py")]
        self.assertEqual([l[:6] for l in others], ["sh -c "] * len(others), others)

    def test_the_sheet_reaches_phones_only_through_the_tool_and_spares_the_shared_motorola(self):
        sheet = plan8b_sheet()
        lines = plan8b_lines(sheet)
        for l in lines:
            for bad in ("journalctl", "kill-server", "start-server", "adb reconnect", "reboot",
                        "lantern-acceptance-8a", "~/lantern-acceptance ", "secret-tool",
                        "kwallet", "busctl monitor", "--secs"):
                self.assertNotIn(bad, l)
        adb = [l for l in lines if " adb " in l or l.startswith("adb")]
        sleep = PREFIX8B + "run -- adb -s ZD222LMDFV shell input keyevent KEYCODE_SLEEP"
        self.assertEqual(set(adb), {sleep})
        per_step = {b: plan8b_lines(t).count(sleep) for b, t in plan8b_steps(sheet).items()}
        self.assertEqual(per_step, {"B0": 0, "B1": 0, "B2": 0, "B3": 0, "B4": 1, "B5": 1})
        for words in ("never runs `adb kill-server`, `adb start-server`",
                      "`adb reconnect` or a reboot", "never asks him to replug the Motorola",
                      "the Motorola gate", "`TCS FREE` is needed",
                      "whether a call is running on the Motorola",
                      "never looks for, stops or restarts that"):
            self.assertIn(words, " ".join(sheet.split()))
        steps = plan8b_steps(sheet)
        self.assertEqual(list(steps), ["B0", "B1", "B2", "B3", "B4", "B5"])
        for b in ("B1", "B2", "B3", "B4"):
            self.assertIn("Motorola gate first", " ".join(steps[b].split()), b)
            self.assertTrue(plan8b_lines(steps[b])[0].startswith(PREFIX8B + "attached "), b)

    def test_the_sheet_states_its_costs_and_rules(self):
        sheet = " ".join(plan8b_sheet().split())
        for words in ("Plan 8a's R1 baseline recorded 0", "takes **its own** baseline",
                      "never against Plan 8a's", "If you stop before the end",
                      "he types the PIN **once**", "Each re-run of item 54 costs one more",
                      "**he types nothing**", "No step types a wrong PIN on purpose",
                      "this sheet never switches the row on",
                      "the saved-PIN path through an agent was not run on a phone",
                      "--manual --only 54",
                      "The operator does every click", "No cable is pulled in this sheet",
                      "never interleaved with this sheet", "zen 20e9318", "zen ZD222LMDFV",
                      "Do Not Disturb", "`ATTEMPT IN FLIGHT`", "`choices` `AS FOUND` per phone",
                      "the Remember row's state", "Check while you're there",
                      "`KEYCODE_PASTE`", "`getPrimaryClip()`", "`dumpsys trust`",
                      "while the PC is locked"):
            self.assertIn(words, sheet)
        b0 = " ".join(plan8b_steps(plan8b_sheet())["B0"].split()).replace(" > ", " ")
        for words in ("type its PIN once", "never anywhere else", "never switches the row",
                      "costs nothing when that PIN is right", "put back afterwards",
                      "Your PC clipboard is not changed", "Test notifications pop up"):
            self.assertIn(words, b0)

    def test_a_fresh_journal_pin_right_before_every_session_start_and_stop(self):
        """R1: the line before each install, suite run, connect, restore-flags, start and
        reconnect is `journal pin`; the Quit follows the second `journal pin` of B5's first
        block; and the cost is said up front."""
        steps = plan8b_steps(plan8b_sheet())
        starts = 0
        for b in ("B1", "B2", "B3", "B4", "B5"):
            lines = [l for l in plan8b_lines(steps[b]) if l.startswith(PREFIX8B)]
            for i, l in enumerate(lines):
                argv = plan8b_argv(l)
                if (argv[:1] in (["connect"], ["restore-flags"], ["reconnect"])
                        or "build.py install" in l
                        or ("device_test.py" in l and "--restore-permissions" not in l)
                        or "systemctl --user start lanternd" in l):
                    starts += 1
                    with self.subTest(b=b, line=l):
                        self.assertGreater(i, 0)
                        self.assertEqual(plan8b_argv(lines[i - 1])[:2], ["journal", "pin"])
        self.assertEqual(starts, 8)  # B1 1, B2 1, B3 2, B4 1, B5 restore-flags, start, reconnect
        # B5's --restore-permissions runs with lanternd down (it starts no session): right after
        # the Quit's wait-down, before the start.
        b5 = [plan8b_argv(l) for l in plan8b_lines(steps["B5"]) if l.startswith(PREFIX8B)]
        rp = next(i for i, a in enumerate(b5) if "--restore-permissions" in a)
        self.assertEqual(b5[rp - 1][:1], ["wait-down"])
        b5 = steps["B5"]
        first = plan8a_blocks(b5)[0].split("\n")
        first = [l.strip() for l in first if l.strip()]
        self.assertEqual(plan8b_argv(first[-1]), ["journal", "pin"])
        self.assertEqual(plan8b_argv(first[-2]), ["restore-flags"])
        sheet = " ".join(plan8b_sheet().split()).replace(" > ", " ")
        for words in ("A fresh `journal pin` right before every line that can start a Motorola "
                      "session or stop lanternd", "makes Lantern **forget his saved PIN**",
                      "**Lantern's automatic saved-PIN attempts**",
                      "Plan 7 types the saved PIN once each time a Motorola session starts while "
                      "the phone is locked", "the first one is **one wrong attempt**",
                      "Lantern also types your saved PIN once by itself whenever this sheet "
                      "starts a Motorola session while the phone is locked",
                      "I never restart Lantern while such an attempt is running"):
            self.assertIn(words, sheet)

    def test_each_phones_lock_is_recorded_first_and_put_back_last(self):
        """R2 and T8: B1 records both phones' lock before anything and reads `procs` on both
        before the accessibility baseline; B5 compares both after the last session start and
        locks a Motorola found locked back with the one lock line."""
        steps = plan8b_steps(plan8b_sheet())
        b1 = [plan8b_argv(l) for l in plan8b_lines(steps["B1"])]
        self.assertEqual(b1[:4], [["attached", X], ["attached", M], ["phone-lock", X, "--record"],
                                  ["phone-lock", M, "--record"]])
        for s in (X, M):
            self.assertLess(b1.index(["procs", s]), b1.index(["a11y", X, "--record"]))
        b5 = [plan8b_argv(l) for l in plan8b_lines(steps["B5"])]
        cmp_m = b5.index(["phone-lock", M, "--compare"])
        self.assertLess(b5.index(["reconnect"]), b5.index(["phone-lock", X, "--compare"]))
        self.assertLess(b5.index(["reconnect"]), cmp_m)
        self.assertEqual(b5[cmp_m - 2][:2], ["journal", "pin"])
        self.assertEqual(b5[cmp_m + 1:], [
            ["run", "--", "adb", "-s", M, "shell", "input", "keyevent", "KEYCODE_SLEEP"],
            ["phone-lock", M, "--wait-locked", "30"], ["phone-lock", M, "--compare"]])
        text = " ".join(steps["B5"].split())
        for words in ("`ZD222LMDFV DIFFERS: found PHONE LOCKED, now PHONE UNLOCKED`: lock it back",
                      "a plain lock opens no stretch, so Lantern types nothing",
                      "`DIFFERS: found PHONE UNLOCKED, now PHONE LOCKED`: tell him; he unlocks it "
                      "himself", "this sheet never types his PIN"):
            self.assertIn(words, text)

    def test_b3_and_b4_ready_the_motorola_and_b4_needs_pin_rejected_false(self):
        """R4 (B3 connects a Motorola B2's pinned run left waiting, then settles it ready, before
        its lock read and item 54) and T7 (B4 requires pin_rejected=False and states the cost of
        a changed PIN without asking him)."""
        steps = plan8b_steps(plan8b_sheet())
        for b in ("B3", "B4"):
            argv = [plan8b_argv(l) for l in plan8b_lines(steps[b])]
            order = [argv.index(x) for x in (["phones"], ["connect", M], ["settle", M, "ready"],
                                              ["phone-lock", M])]
            self.assertEqual(order, sorted(order), b)
        b3 = [plan8b_argv(l) for l in plan8b_lines(steps["B3"])]
        self.assertLess(b3.index(["mark", "b3"]), [i for i, a in enumerate(b3)
                                                     if "tools/device_test.py" in a][0])
        b4 = " ".join(steps["B4"].split())
        for words in ("**and `pin_rejected=False`**", "Nothing is asked of him",
                      "makes B4's attempt one wrong attempt",
                      ):
            self.assertIn(words, b4)
        # Fix round 2 (F2-R1): no race step; m-PC1 is a known minor that no sheet step checks
        full = (HERE.parent / "docs/HANDOFF.md").read_text()
        self.assertNotRegex(full, r"\bb4b\b")  # (`3b4b74e` is an old commit)
        for gone in ("B4's race", "B4 race", "fingerprint unlock lands"):
            self.assertNotIn(gone, full)
        self.assertNotRegex(full, r"\brace check")  # ("grace check" is item 31's)
        flat = " ".join(full.split())
        # decision 3's note and the known minor both, never the old `ok=false` wording
        self.assertEqual(flat.count("`unlock result ok=true reason=already unlocked` then `saved "
                                    "PIN: unlocked the phone`"), 2)
        self.assertNotIn("ok=false reason=already unlocked", flat)
        self.assertIn("no sheet step checks it", flat)

    def test_the_seed_and_the_large_clip_and_the_observations(self):
        """T5 (the seed is followed by his PC-clipboard check), F6 (the large-clip observation
        only over the disposable text, which it puts back), item 52's focus observation and the
        WAVE-A placeholder gone."""
        sheet = " ".join(plan8b_sheet().split())
        for words in ("ask him to check that his PC clipboard still holds what he last copied",
                      "only when B2 seeded the Xiaomi", "`clip_unavailable` instead of "
                      "`too_large`", "The last two lines put the disposable text back",
                      "if the 3 s read still shows the notification's display, record that",
                      "on an **already open** window of a locked Motorola"):
            self.assertIn(words, sheet)
        self.assertNotIn("<WAVE-A", plan8b_sheet())
        b2 = [l for l in plan8b_lines(plan8b_steps(plan8b_sheet())["B2"])]
        big = [i for i, l in enumerate(b2) if "b2-big" in l]
        self.assertEqual(len(big), 2)
        self.assertIn("--text-file b2-seed", b2[big[1] + 2])  # the seed put back after it

    def run_gate(self, home, lockfile=None, pgrep_rc=1):
        """The sheet's Motorola gate snippet with a scratch HOME and a stand-in pgrep, passed per
        command (never exported)."""
        gate = [l for l in plan8b_lines(plan8b_sheet()) if "tcs_login.lock" in l]
        self.assertEqual(len(gate), 1)
        binp = Path(home) / "bin"
        binp.mkdir(exist_ok=True)
        (binp / "pgrep").write_text(f"#!{PYTHON}\nimport sys\nsys.exit({pgrep_rc})\n")
        (binp / "pgrep").chmod(0o755)
        if lockfile is not None:
            (Path(home) / ".hermes/state").mkdir(parents=True, exist_ok=True)
            (Path(home) / ".hermes/state/tcs_login.lock").write_text(lockfile)
        env = dict(os.environ, HOME=str(home), PATH=safe_path(binp))
        r = subprocess.run(["sh", "-c", gate[0][len("sh -c "):].strip("'")], env=env,
                           capture_output=True, text=True, timeout=10)
        return r.stdout.strip()

    def test_the_motorola_gate_snippet_says_free_only_when_nothing_holds_the_motorola(self):
        import subprocess as sp
        dead = sp.Popen(["true"])
        dead.wait()
        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as h:
            self.assertEqual(self.run_gate(h), "TCS FREE")
        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as h:
            self.assertEqual(self.run_gate(h, f"{dead.pid} 1700000000\n"), "TCS FREE")
        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as h:
            self.assertEqual(self.run_gate(h, f"{os.getpid()} 1700000000\n"),
                             f"TCS BUSY (pid {os.getpid()})")
        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as h:
            self.assertEqual(self.run_gate(h, pgrep_rc=0), "TCS BUSY (a tcs run)")

    def test_the_seed_snippet_writes_exactly_the_disposable_text(self):
        seed = [l for l in plan8b_lines(plan8b_sheet()) if "b2-seed'" in l]
        self.assertEqual(len(seed), 1)
        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as h:
            (Path(h) / "lantern-acceptance-8b").mkdir()
            subprocess.run(["sh", "-c", seed[0][len("sh -c "):].strip("'")],
                           env=dict(os.environ, HOME=h, PATH=safe_path()), check=True, timeout=10)
            text = (Path(h) / "lantern-acceptance-8b/b2-seed").read_text()
        self.assertEqual(text, "lantern-acceptance-8b seed")
        self.assertIn(f"chars={len(text)} sensitive=no", plan8b_sheet())

    # The sheet end to end in the fake world, its own lines in its order. Capitals are Sahaj's,
    # the phone's or Lantern's acts.
    def run_8b(self, w, moto_step):
        sheet = plan8b_sheet()
        steps = plan8b_steps(sheet)
        log = []

        def acc_(argv):
            rc, out = w.acc(*argv)
            log.append((" ".join(argv), rc, out))
            return rc, out

        def lines(step, skip=()):
            for l in plan8b_lines(steps[step]):
                if l.startswith(PREFIX8B) and not any(s in l for s in skip):
                    yield plan8b_argv(l)

        for argv in lines("B1"):
            acc_(argv)
            if argv[:1] == ["phones"]:
                for s in (X, M):
                    if w.flags(s)["live"]:
                        acc_(["settle", s, "ready"])
        b2 = list(lines("B2", skip=("b2-seed", "b2-big")))
        for argv in b2:
            rc, out = acc_(argv)
            if argv[:1] == ["phones"] and not re.search(rf"{X}\s.*ready", out):
                acc_(["connect", X])
        ready = False
        for argv in lines(moto_step):
            if argv[:1] == ["phones"]:
                rc, out = acc_(argv)
                ready = bool(re.search(rf"{M}\s.*ready", out))
                continue
            if ready and argv in (["connect", M], ["settle", M, "ready"]):
                continue  # the sheet's connect lines are only for a Motorola not ready
            rc, out = acc_(argv)
            if argv == ["phone-lock", M] and "PHONE LOCKED" in out and moto_step == "B3":
                w.update(lambda d: d["phones"][M].update(locked=False))  # HE UNLOCKS IT
            if argv[:2] == ["mcp", "unlock_phone"]:  # LANTERN TYPES THE SAVED PIN
                w.update(lambda d: d["phones"][M].update(locked=False))
                w.update(lambda d: d["mcp"].update(unlock={"outcome": "already_unlocked"}))
        compared, lockback = False, False
        for argv in lines("B5"):
            if argv[:1] == ["wait-down"]:
                w.quit()  # THE OPERATOR CLICKS QUIT
            back = "KEYCODE_SLEEP" in argv or argv[-2:] == ["--wait-locked", "30"] or (
                argv == ["phone-lock", M, "--compare"] and compared)
            if back and not lockback:
                continue  # the lock-back lines: only when found locked and now unlocked
            rc, out = acc_(argv)
            if argv == ["phone-lock", M, "--compare"] and not compared:
                compared = True
                lockback = "found PHONE LOCKED, now PHONE UNLOCKED" in out
        return log

    def check_8b(self, w, log):
        last = {}
        for cmd, rc, out in log:
            last[cmd] = (rc, out)
            self.assertNotIn("Traceback", out, cmd)
            self.assertNotIn(MARKER, out, cmd)
            self.assertFalse(out.startswith(("UNKNOWN", "REFUSED", "BAD ENV", "ABSENT")),
                             (cmd, out))
        self.assertEqual(last["choices"][0], 0, last["choices"][1])
        self.assertEqual(last["unit"][0], 0, last["unit"][1])
        for s in (X, M):
            rc, out = last[f"a11y {s} --compare"]
            self.assertIn(f"{s} SAME AS RECORDED", out)
        self.assertTrue(last["windows-new b1"][1].startswith("NO NEW WINDOWS since b1"),
                        last["windows-new b1"][1])
        self.assertFalse(w.phone(X).get("test_screen"))
        self.assertIn("TEST SCREEN OFF", last[f"test-screen {X} off"][1])
        return last

    def world_8b(self, w, remember):
        w.update(lambda d: (d.update(mcp={"windows": [], "tree": TREE, "png": PNG64,
                                          "track": True,
                                          "clip": {"text": MARKER, "sensitive": False}}),
                            [d["phones"][s]["settings"].update(
                                {"secure/accessibility_enabled": "0",
                                 "system/accelerometer_rotation": "1",
                                 "system/user_rotation": "0"}) for s in (X, M)]))
        if remember:
            w.update(lambda d: d.update(wallet={"items": {M: [
                "/org/freedesktop/secrets/collection/kdewallet/7"]}}))

    def test_the_plan8b_sheet_xiaomi_live_motorola_waiting_row_off_ends_as_found(self):
        with World(two_phones()) as w:
            w.record(X, live=True)
            w.fake("start", X)
            w.record(M)
            self.world_8b(w, remember=False)
            w.update(lambda d: d["phones"][M].update(locked=True))  # found locked
            log = self.run_8b(w, "B3")
            last = self.check_8b(w, log)
            self.assertIn(f"{X}: AS FOUND: step 1 live", last["choices"][1])
            self.assertIn(f"{M}: AS FOUND: step 1 waiting", last["choices"][1])
            self.assertRegex(last["flags"][1], rf"(?m)^{M} .*remember_pin=False ")
            # R4: B3 connected the Motorola (the pinned B2 run left it waiting) before item 54
            cmds = [c for c, r, o in log]
            self.assertEqual(cmds.count(f"connect {M}"), 1)
            self.assertLess(cmds.index(f"connect {M}"), cmds.index(f"phone-lock {M}"))
            self.assertLess(cmds.index(f"phone-lock {M}"), cmds.index("mark b3"))
            # R2: found locked, unlocked for B3, locked back in B5 and compared AS FOUND
            self.assertIn(f"RECORDED: {M} PHONE LOCKED", dict((c, o) for c, r, o in log)[
                f"phone-lock {M} --record"])
            self.assertEqual(last[f"phone-lock {M} --compare"][1].strip(),
                             f"{M} AS FOUND: PHONE LOCKED")
            sleeps = [c["argv"] for c in w.calls() if c["tool"] == "phone:input"]
            self.assertEqual(sleeps, [["keyevent", "KEYCODE_SLEEP"]])

    def test_the_plan8b_sheet_xiaomi_waiting_motorola_live_row_on_ends_as_found(self):
        with World(two_phones()) as w:
            w.record(M, live=True, remember_pin=True)
            w.fake("start", M)
            w.record(X)
            self.world_8b(w, remember=True)
            log = self.run_8b(w, "B4")
            last = self.check_8b(w, log)
            self.assertIn(f"{X}: AS FOUND: step 1 waiting", last["choices"][1])
            self.assertIn(f"{M}: AS FOUND: step 1 live", last["choices"][1])
            self.assertRegex(last["flags"][1], rf"(?m)^{M} .*remember_pin=True ")
            self.assertIn(f"{M}: 1 saved", last[f"saved-pins {M}"][1])
            got = [o for c, r, o in log if c.startswith("mcp unlock_phone")]
            self.assertEqual([g.splitlines()[1] for g in got],
                             ["outcome=unlocked", "outcome=already_unlocked"])  # B4, its check
            self.assertIn(f"{M} PHONE LOCKED after", last[f"phone-lock {M} --wait-locked 30"][1])
            self.assertIn(f"{M} PHONE UNLOCKED", last[f"phone-lock {M}"][1])
            sleeps = [c["argv"] for c in w.calls() if c["tool"] == "phone:input"]
            self.assertEqual(sleeps, [["keyevent", "KEYCODE_SLEEP"]])  # B4 only
            for s in (X, M):  # R2: found unlocked, ends unlocked
                self.assertEqual(last[f"phone-lock {s} --compare"][1].strip(),
                                 f"{s} AS FOUND: PHONE UNLOCKED")


# ---- Window audio (docs/HANDOFF.md, "Window audio device acceptance") ---------------------------

CALL_APP = "com.example.callapp"  # a stand-in for his call app (its real name never in the repo)
SINK = "alsa_output.usb-Example_Headset_9f3c-00.analog-stereo"
SOURCE = "alsa_input.usb-Example_Headset_9f3c-00.mono-fallback"
TEST_APP = "dev.lantern.test.audio"


def audio_tick(mode="MODE_NORMAL", ins=(), outs=(), sound="on", mic="on", rec=False, echo="on",
         **kw):
    """One read of the phone's audio state and its call window's audio words."""
    au = {"sound": {"state": sound}, "mic": {"state": mic}}
    if rec:
        au["recording"] = True
    if echo is not None:
        au["echo"] = echo
    return dict({"mode": mode, "ins": list(ins), "outs": list(outs), "win_audio": au}, **kw)


IN_SUB, OUT_SUB = "AUDIO_DEVICE_IN_REMOTE_SUBMIX", "AUDIO_DEVICE_OUT_REMOTE_SUBMIX"
CALL = audio_tick("MODE_IN_COMMUNICATION", [IN_SUB], [OUT_SUB], rec=True)


def audio_world(ticks=(), windows=None, **w_extra):
    """Both phones attached, the Motorola's call window open (user 10) and its audio ticks."""
    w = World(two_phones())

    def setup(d):
        d["phones"][M]["audio_seq"] = list(ticks)
        d["windows"] = windows if windows is not None else [
            {"id": 3, "pkg": CALL_APP, "user": 10, "phone": M},
            {"id": 4, "pkg": CALL_APP, "user": 0, "phone": M},  # the same app in user 0
            {"id": 5, "pkg": "com.example.other", "user": 10, "phone": M}]
        d["pactl"] = {"sink": SINK, "source": SOURCE}
        d.update(w_extra)
    w.update(setup)
    return w


class WindowAudioTests(unittest.TestCase):
    """acc.py audio-defaults, audio-watch, wait-free, audio-leftovers (Task 7)."""

    def setUp(self):
        for name, v in (("WATCH_EVERY", 0.0), ("CALL_TAIL", 0.0), ("FREE_EVERY", 0.0)):
            p = mock.patch.object(acc, name, v)
            p.start()
            self.addCleanup(p.stop)

    def pkg_file(self, w, name="call-app.txt", text=CALL_APP + "\n"):
        w.dir.mkdir(parents=True, exist_ok=True)
        (w.dir / name).write_text(text)
        return name

    def test_audio_defaults_same_and_differ(self):
        with audio_world() as w:
            rc, out = w.acc("audio-defaults", "check")
            self.assertEqual(rc, 2)
            self.assertIn("REFUSED: the audio defaults were not recorded", out)
            rc, out = w.acc("audio-defaults", "record")
            self.assertEqual(rc, 0, out)
            self.assertTrue(out.startswith("RECORDED: the default sink and source"), out)
            self.assertEqual(json.loads((w.dir / "audio-defaults.json").read_text()),
                             {"sink": SINK, "source": SOURCE})
            rc, out = w.acc("audio-defaults", "record")  # step 1's record is never overwritten
            self.assertEqual(rc, 2)
            self.assertIn("recorded already", out)
            self.assertEqual(w.acc("audio-defaults", "check"), (0, "defaults same\n"))
            w.update(lambda d: d["pactl"].update(source="lantern-test-source"))
            rc, out = w.acc("audio-defaults", "check")
            self.assertEqual(rc, 1)
            self.assertEqual(out.splitlines()[0], "defaults differ (source)")
            w.update(lambda d: d["pactl"].update(sink="lantern-test-sink"))
            rc, out = w.acc("audio-defaults", "check")
            self.assertEqual((rc, out.splitlines()[0]), (1, "defaults differ (sink, source)"))
            for name in (SINK, SOURCE, "lantern-test-sink", "lantern-test-source"):
                self.assertNotIn(name, out)
            w.update(lambda d: d["pactl"].update(fails=True))  # unreadable is the bad outcome
            rc, out = w.acc("audio-defaults", "check")
            self.assertEqual(rc, 2)
            self.assertTrue(out.startswith("UNKNOWN: pactl get-default-sink"), out)
            self.assertEqual(writes(w.calls()), [])

    def watch(self, w, secs="60"):
        self.pkg_file(w)
        return w.acc("audio-watch", "--serial", M, "--package-file", "call-app.txt", "--user",
                     "10", "--secs", secs)

    def test_audio_watch_verdicts(self):
        before = audio_tick()
        after = audio_tick(rec=False)
        # a call: mode in communication, only the remote submix in and out, recording
        with audio_world([before, before, CALL, CALL, after, after]) as w:
            rc, out = self.watch(w)
            self.assertEqual(rc, 0, out)
            lines = out.splitlines()
            self.assertEqual(lines[-3:], ["CALL_SEEN yes", "ONLY_SUBMIX yes",
                                          "RECORDING_SEEN yes"])
            rows = [l for l in lines if l.startswith("t=")]
            self.assertEqual(len(rows), 3, out)  # only on change: before, the call, after
            self.assertRegex(rows[0], r"^t=\d+ mode=MODE_NORMAL inputs=- outputs=- sound=on "
                                      r"mic=on recording=false echo=on$")
            self.assertRegex(rows[1], rf"^t=\d+ mode=MODE_IN_COMMUNICATION inputs={IN_SUB} "
                                      rf"outputs={OUT_SUB} sound=on mic=on recording=true "
                                      r"echo=on$")
            self.assertEqual(writes(w.calls()), [])
        # the same call with the phone's speaker playing too
        speaker = audio_tick("MODE_IN_COMMUNICATION", [IN_SUB], [OUT_SUB, "AUDIO_DEVICE_OUT_SPEAKER"],
                       rec=True)
        with audio_world([before, CALL, speaker, CALL, after]) as w:
            rc, out = self.watch(w)
            self.assertEqual(rc, 1)
            self.assertEqual(out.splitlines()[-3:], ["CALL_SEEN yes", "ONLY_SUBMIX no",
                                                     "RECORDING_SEEN yes"])
        # the phone's own microphone as an input during the call
        mic = audio_tick("MODE_IN_COMMUNICATION", ["AUDIO_DEVICE_IN_BUILTIN_MIC"], [OUT_SUB],
                   rec=True)
        with audio_world([before, mic, after]) as w:
            self.assertIn("ONLY_SUBMIX no", self.watch(w)[1])
        # no call before --secs: CALL_SEEN no (and nothing else can be judged)
        with audio_world([before]) as w:
            rc, out = self.watch(w, secs="0.2")
            self.assertEqual(rc, 1)
            self.assertEqual(out.splitlines()[-3:], ["CALL_SEEN no", "ONLY_SUBMIX no",
                                                     "RECORDING_SEEN no"])
        # a call in which the app never recorded (a work-profile app's recording not seen)
        quiet = audio_tick("MODE_IN_COMMUNICATION", [IN_SUB], [OUT_SUB], rec=False)
        with audio_world([before, quiet, after]) as w:
            rc, out = self.watch(w)
            self.assertEqual((rc, out.splitlines()[-1]), (1, "RECORDING_SEEN no"))
        # an unreadable read during the call: never counted as seen, and exit 2
        blind = dict(CALL, routes_fail=True)
        with audio_world([before, CALL, blind, after]) as w:
            rc, out = self.watch(w)
            self.assertEqual(rc, 2)
            self.assertIn("ONLY_SUBMIX no", out)
            self.assertIn("inputs=? outputs=?", out)
            self.assertIn("UNREAD: 1 facts could not be read", out)
        # the window closed (or not open): its words are `none`
        with audio_world([before], windows=[]) as w:
            self.assertIn("sound=none mic=none recording=false echo=none",
                          self.watch(w, secs="0.1")[1])

    def test_audio_watch_reads_the_package_from_the_file_only(self):
        with audio_world([audio_tick(), CALL, audio_tick()]) as w:
            rc, out = self.watch(w)
            self.assertEqual(rc, 0, out)
            self.assertNotIn(CALL_APP, out)
            for c in w.calls():
                self.assertNotIn(CALL_APP, " ".join(c["argv"]), c)
            # the right window: user 10 on the Motorola, not user 0's or another app's
            self.assertIn("recording=true", out)
            ap = acc.parser()
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                ap.parse_args(["audio-watch", "--serial", M, "--user", "10", "--secs", "1"])
            self.pkg_file(w, "bad.txt", "com.example.a com.example.b\n")
            rc, out = w.acc("audio-watch", "--serial", M, "--package-file", "bad.txt",
                            "--user", "10", "--secs", "1")
            self.assertEqual(rc, 2)
            self.assertIn("REFUSED: the package file does not hold one package name", out)
            outside = w.root / "elsewhere.txt"
            outside.write_text(CALL_APP)
            rc, out = w.acc("audio-watch", "--serial", M, "--package-file", str(outside),
                            "--user", "10", "--secs", "1")
            self.assertEqual(rc, 2)
            self.assertIn("must name a file in the backup directory", out)

    def test_audio_watch_reads_no_stdin(self):
        """No input() and no stdin read in the tool's audio commands, and its children get
        /dev/null as stdin (a real child, run's own runner)."""
        src = (HERE / "acc.py").read_text()
        body = src[src.index("# ---- Window audio"):src.index("# ---- main")]
        self.assertNotIn("input(", body)
        self.assertNotIn("sys.stdin", body)
        d = Path(tempfile.mkdtemp(prefix="acc-stdin-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "adb").write_text("#!/bin/sh\nif read x; then echo GOT; else echo EOF; fi\n")
        (d / "adb").chmod(0o755)
        r, wfd = os.pipe()  # this process's stdin holds a line a child could read
        os.write(wfd, b"typed\n")
        os.close(wfd)
        saved = os.dup(0)
        os.dup2(r, 0)
        try:
            with mock.patch.dict(os.environ, {"PATH": safe_path(d)}):
                got = acc.run("adb", "devices")[1]
        finally:
            os.dup2(saved, 0)
            os.close(saved)
            os.close(r)
        self.assertEqual(got, "EOF\n")

    def busy_file(self, w, **cond):
        """busy.json with both keys (M2): the given ones, else a lock file that does not exist
        and a pattern nothing matches (the fake pgrep answers from its sequence anyway)."""
        cond = dict({"lock_file": str(w.root / "no-such.lock"), "pattern": "[n]o-match"}, **cond)
        w.dir.mkdir(parents=True, exist_ok=True)
        (w.dir / "busy.json").write_text(json.dumps(cond))

    def wait_free(self, w, *extra):
        ran = []
        with mock.patch.object(acc, "exec_command", lambda argv: ran.append(argv) or 0):
            rc, out = w.acc("wait-free", "--serial", M, *extra, "--", "python3", "-u",
                            "tools/device_test.py", "--only", "55")
        return rc, out, ran

    def mode_reads(self, w):
        return sum(1 for c in w.calls() if c["tool"] == "phone:dumpsys" and c["argv"] == ["audio"])

    def test_wait_free_waits_for_two_free_reads(self):
        with audio_world(pgrep_seq=[True, False, True, False, False]) as w:
            self.busy_file(w, pattern="[t]cs_(mail|login)\\.py")
            rc, out, ran = self.wait_free(w, "--busy", "busy.json")
            self.assertEqual(rc, 0, out)
            self.assertEqual(ran, [["python3", "-u", "tools/device_test.py", "--only", "55"]])
            pg = [c["argv"] for c in w.calls() if c["tool"] == "pgrep"]
            self.assertEqual(pg, [["-af", "[t]cs_(mail|login)\\.py"]] * 5)
            self.assertEqual(self.mode_reads(w), 5)
            words = [l.split(" ", 1)[1] for l in out.splitlines() if l.startswith("t=")]
            self.assertEqual(words, ["BUSY: a matching process runs", "FREE",
                                     "BUSY: a matching process runs", "FREE"])
            self.assertRegex(out.splitlines()[-1], r"^FREE twice \d+ s apart: running the "
                                                   r"command$")
            self.assertNotIn("tcs", out)  # never the pattern or a process
            self.assertEqual(writes(w.calls()), [])
        # its own command line matching the pattern is not a TCS run
        with audio_world(pgrep_seq=["self", "self"]) as w:
            self.busy_file(w, pattern="wait-free")
            rc, out, ran = self.wait_free(w, "--busy", "busy.json")
            self.assertEqual((rc, len(ran), self.mode_reads(w)), (0, 1, 2), out)
        # a lock file whose process runs (this test's own pid), then gone
        with audio_world() as w:
            lock = w.root / "tcs_login.lock"
            lock.write_text(f"{os.getpid()} 1700000000\n")
            self.busy_file(w, lock_file=str(lock))
            n = {"reads": 0}
            real = acc.busy_why

            def why(serial, busy):
                n["reads"] += 1
                if n["reads"] == 3:
                    lock.unlink()  # the TCS run ends
                return real(serial, busy)
            with mock.patch.object(acc, "busy_why", why):
                rc, out, ran = self.wait_free(w, "--busy", "busy.json")
            self.assertEqual((rc, len(ran), n["reads"]), (0, 1, 4))
            self.assertIn("BUSY: the lock file's process runs", out)
        # a dead pid in the lock file is free
        with audio_world() as w:
            dead = subprocess.Popen(["true"])
            dead.wait()
            lock = w.root / "tcs_login.lock"
            lock.write_text(f"{dead.pid} 1700000000\n")
            self.busy_file(w, lock_file=str(lock))
            rc, out, ran = self.wait_free(w, "--busy", "busy.json")
            self.assertEqual((rc, len(ran), self.mode_reads(w)), (0, 1, 2))

    def test_wait_free_waits_for_normal_mode(self):
        call = {"mode": "MODE_IN_COMMUNICATION"}
        normal = {"mode": "MODE_NORMAL"}
        with audio_world([call, normal, call, call, normal, normal]) as w:
            rc, out, ran = self.wait_free(w)
            self.assertEqual((rc, len(ran)), (0, 1), out)
            self.assertEqual(self.mode_reads(w), 6)
            self.assertIn("BUSY: the phone's audio mode is MODE_IN_COMMUNICATION", out)
        # never free within --secs: nothing run
        with audio_world([call]) as w:
            rc, out, ran = self.wait_free(w, "--secs", "0.05")
            self.assertEqual((rc, ran), (1, []))
            self.assertIn("STILL BUSY after 0 s: nothing run", out)

    def test_wait_free_unreadable_is_busy(self):
        bad = {"mode": "MODE_NORMAL", "fails": True}
        normal = {"mode": "MODE_NORMAL"}
        with audio_world([normal, bad, normal, bad, normal, normal]) as w:
            rc, out, ran = self.wait_free(w)
            self.assertEqual((rc, len(ran), self.mode_reads(w)), (0, 1, 6), out)
            self.assertIn("BUSY: the phone's audio mode can't be read", out)
        with audio_world(pgrep_seq=["fails", False, False]) as w:  # pgrep can't tell
            self.busy_file(w, pattern="x")
            rc, out, ran = self.wait_free(w, "--busy", "busy.json")
            self.assertEqual((rc, len(ran)), (0, 1))
            self.assertIn("BUSY: pgrep could not tell", out)
        with audio_world() as w:  # a busy file that can't be read: refused, nothing run
            w.dir.mkdir(parents=True)
            (w.dir / "busy.json").write_text("{not json")
            rc, out, ran = self.wait_free(w, "--busy", "busy.json", "--secs", "0.5")
            self.assertEqual((rc, ran), (2, []))
            self.assertIn("REFUSED: BAD BUSY FILE: it can't be read", out)
            rc, out, ran = self.wait_free(w, "--busy", "missing.json", "--secs", "0.5")
            self.assertEqual((rc, ran), (2, []))
        with audio_world() as w:  # a lock file holding no pid is busy
            lock = w.root / "x.lock"
            lock.write_text("garbage\n")
            self.busy_file(w, lock_file=str(lock))
            rc, out, ran = self.wait_free(w, "--busy", "busy.json", "--secs", "0.05")
            self.assertEqual((rc, ran), (1, []))
            self.assertIn("BUSY: the lock file holds no pid", out)
        with audio_world() as w:  # the phone gone from adb: busy, never free
            w.update(lambda d: d["phones"][M].update(attached=False))
            rc, out, ran = self.wait_free(w, "--secs", "0.05")
            self.assertEqual((rc, ran), (1, []))

    def test_only_submix_needs_both_submix_devices_seen(self):
        """M1: a call whose routes read empty (or only one side) proves nothing."""
        for ins, outs in (([], []), ([], [OUT_SUB]), ([IN_SUB], [])):
            call = audio_tick("MODE_IN_COMMUNICATION", ins, outs, rec=True)
            with audio_world([audio_tick(), call, audio_tick()]) as w:
                rc, out = self.watch(w)
                self.assertEqual((rc, out.splitlines()[-2]), (1, "ONLY_SUBMIX no"), (ins, outs))

    def test_audio_watch_ends_after_the_call_not_at_secs(self):
        """M1: the tail after the call ends the watch (CALL_TAIL patched to 0 here): three
        reads, not a run to --secs."""
        with audio_world([audio_tick(), CALL, audio_tick()]) as w:
            rc, out = self.watch(w, secs="5")
            self.assertEqual(rc, 0, out)
            self.assertEqual(self.mode_reads(w), 3)
        with mock.patch.object(acc, "CALL_TAIL", 0.3):  # a real tail: more reads, still < secs
            with audio_world([audio_tick(), CALL, audio_tick()]) as w:
                rc, out = self.watch(w, secs="30")
                self.assertEqual(rc, 0, out)
                self.assertGreater(self.mode_reads(w), 3)

    def test_a_ringtone_is_not_a_call(self):
        """M1: MODE_RINGTONE (the phone ringing) is not counted as a call."""
        ring = audio_tick("MODE_RINGTONE", [], ["AUDIO_DEVICE_OUT_SPEAKER"])
        with audio_world([audio_tick(), ring, audio_tick()]) as w:
            rc, out = self.watch(w, secs="3")
            self.assertGreaterEqual(self.mode_reads(w), 3)  # the ringtone was read
            self.assertIn("mode=MODE_RINGTONE", out)
            self.assertEqual(rc, 1)
            self.assertEqual(out.splitlines()[-3], "CALL_SEEN no")
        call = audio_tick("MODE_IN_CALL", [IN_SUB], [OUT_SUB], rec=True)
        with audio_world([audio_tick(), call, audio_tick()]) as w:
            self.assertEqual(self.watch(w)[0], 0)

    def test_a_bad_busy_file_refuses_and_never_skips_the_tcs_check(self):
        """M2: missing, null, empty or extra keys and a file outside the backup directory each
        refuse (BAD BUSY FILE) before any wait; nothing is run."""
        bad = ({}, {"pattern": "x"}, {"lock_file": "/x.lock"},
               {"lock_file": None, "pattern": "x"}, {"lock_file": "/x.lock", "pattern": ""},
               {"lock_file": "/x.lock", "pattern": "x", "other": "y"},
               {"lock_file": "/x.lock", "pattern": 3}, ["/x.lock", "x"])
        for doc in bad:
            with audio_world() as w:
                w.dir.mkdir(parents=True, exist_ok=True)
                (w.dir / "busy.json").write_text(json.dumps(doc))
                rc, out, ran = self.wait_free(w, "--busy", "busy.json", "--secs", "0.5")
                self.assertEqual((rc, ran), (2, []), doc)
                self.assertTrue(out.startswith("REFUSED: BAD BUSY FILE: it must be"), out)
                self.assertEqual(self.mode_reads(w), 0, doc)
        with audio_world() as w:
            outside = w.root / "busy.json"
            outside.write_text(json.dumps({"lock_file": "/x.lock", "pattern": "x"}))
            rc, out, ran = self.wait_free(w, "--busy", str(outside), "--secs", "0.5")
            self.assertEqual((rc, ran), (2, []))
            self.assertIn("BAD BUSY FILE: --busy must name a file in the backup directory", out)
        with audio_world(pgrep_seq=[False, True]) as w:  # changed to bad mid-wait: busy
            self.busy_file(w)
            real = acc.busy_conditions
            n = {"calls": 0}

            def cond(name):
                n["calls"] += 1
                if n["calls"] == 3:
                    (w.dir / "busy.json").write_text("{}")
                return real(name)
            with mock.patch.object(acc, "busy_conditions", cond):
                rc, out, ran = self.wait_free(w, "--busy", "busy.json", "--secs", "0.5")
            self.assertEqual((rc, ran), (1, []))
            self.assertIn("BUSY: BAD BUSY FILE", out)

    def test_wait_free_runs_the_command_in_its_place_with_the_clean_environment(self):
        got = {}

        def execvpe(f, argv, env):
            got.update(f=f, argv=argv, env=env)
            raise OSError(2, "gone")
        with mock.patch.object(acc.os, "execvpe", execvpe), \
                mock.patch.dict(os.environ, {"LANTERN_SERIAL": "Q"}):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(acc.exec_command(["python3", "x.py"]), 2)
        self.assertEqual((got["f"], got["argv"]), ("python3", ["python3", "x.py"]))
        self.assertNotIn("LANTERN_SERIAL", got["env"])
        self.assertEqual(out.getvalue(), "NOT RUN: python3: FileNotFoundError\n")

    def test_audio_leftovers_counts(self):
        fifo = Path(acc.RUNTIME_DIR) / "lantern-test-audio"
        with audio_world() as w:
            rc, out = w.acc("audio-leftovers", "--serial", M)
            self.assertEqual(rc, 0, out)
            self.assertEqual(out.splitlines(), [
                "test modules: 0", "seam variables: 0", "test apps: 0", "cap file: absent",
                "FIFO directory: absent", "lantern streams: 0", "none left"])
            self.assertEqual(writes(w.calls()), [])

            def leave(d):
                d["pactl"]["rig"] = {"modules": ["sink", "source"], "sound": [3], "mic": [3],
                                     "echo": True}
                d["env"]["LANTERN_DEBUG_AUDIO_SINK"] = "lantern-test-sink"
                d["env"]["LANTERN_SERIAL"] = M  # not a seam of this rig
                d["phones"][M]["packages"] = [TEST_APP, "dev.lantern.test.audio.b",
                                              "dev.lantern.companion"]
                d["phones"][M]["cap"] = True
            w.update(leave)
            fifo.mkdir()
            try:
                rc, out = w.acc("audio-leftovers", "--serial", M)
            finally:
                fifo.rmdir()
            self.assertEqual(rc, 1, out)
            lines = out.splitlines()
            self.assertEqual(lines[:6], [
                "test modules: 2", "seam variables: 1", "test apps: 2", "cap file: present",
                "FIFO directory: present", "lantern streams: 3"])
            self.assertEqual(lines[6], "left; remove with:")
            self.assertEqual(lines[7:11], [
                "  pactl unload-module 20; pactl unload-module 21",
                "  systemctl --user unset-environment LANTERN_DEBUG_AUDIO_SINK "
                "LANTERN_DEBUG_AUDIO_SOURCE, then restart lanternd through the sheet's "
                "wait-free line (it closes every Lantern window)",
                f"  adb -s {M} uninstall {TEST_APP}",
                f"  adb -s {M} uninstall dev.lantern.test.audio.b"])
            self.assertEqual(lines[11], f"  adb -s {M} shell rm -f "
                                        "/data/local/tmp/lantern-test-audio-cap")
            self.assertEqual(lines[12], f"  rm -r {fifo}")
            self.assertIn("lanternd's own players", lines[13])
            self.assertNotIn("none left", out)
            self.assertEqual(writes(w.calls()), [])
            # an unreadable fact is never \"none\"
            w.update(lambda d: d["pactl"].update(fails=True))
            rc, out = w.acc("audio-leftovers", "--serial", M)
            self.assertEqual(rc, 2)
            self.assertIn("test modules: UNKNOWN (pactl list: exit 1)", out)
            self.assertIn("UNKNOWN: test modules, lantern streams could not be read", out)
            self.assertNotIn("none left", out)
            w.update(lambda d: (d["pactl"].update(fails=False),
                                d["phones"][M].update(attached=False)))
            rc, out = w.acc("audio-leftovers", "--serial", M)
            self.assertEqual(rc, 2)
            self.assertIn("test apps: UNKNOWN", out)
            self.assertIn("cap file: UNKNOWN", out)

    def test_audio_leftovers_counts_only_the_test_nodes(self):
        """A module of his named like the test nodes but not one of them is not counted."""
        listing = ("4\tmodule-null-sink\tsink_name=lantern-test-sinkhole\n"
                   "5\tmodule-pipe-sink\tsink_name=my-lantern-test-sink-2\n"
                   "6\tmodule-pipe-source\tsource_name=lantern-test-source file=/x\n")
        self.assertEqual([m.group(0) for l in listing.splitlines()
                          if (m := acc.TEST_NODE.search(l.split("\t")[2]))],
                         ["lantern-test-source"])

    def test_audio_commands_print_no_names(self):
        phone_name = "edge 50 pro"
        with audio_world([audio_tick(), CALL, audio_tick()], pgrep_seq=[True, False, False]) as w:
            w.update(lambda d: d["pactl"].update(rig={"sound": [3]}))
            self.busy_file(w, pattern="[t]cs_login")
            outs = [w.acc("audio-defaults", "record")[1], w.acc("audio-defaults", "check")[1],
                    self.watch(w)[1], self.wait_free(w, "--busy", "busy.json")[1],
                    w.acc("audio-leftovers", "--serial", M)[1]]
            w.update(lambda d: d["pactl"].update(sink="alsa_output.usb-Other_Dock_77",
                                                 source="bluez_input.AA_BB"))
            outs.append(w.acc("audio-defaults", "check")[1])
            text = "\n".join(outs)
            for name in (CALL_APP, "com.example.other", SINK, SOURCE, phone_name, "tcs",
                         "Other_Dock", "bluez_input",
                         "Firefox", "AudioMix", "Port ID", "Actual mode"):
                self.assertNotIn(name, text)
            self.assertNotIn("Traceback", text)

    def test_audio_commands_through_the_real_runner(self):
        """A missing and a hung pactl through acc's own child runner (a real child on a scratch
        PATH, the tripwire after it): a word, never a traceback, nothing recorded."""
        d = Path(tempfile.mkdtemp(prefix="acc-pactl-"))
        self.addCleanup(shutil.rmtree, d, True)
        home = d / "home"
        (home / "acc").mkdir(parents=True)
        env = {"PATH": safe_path(d), "HOME": str(home)}
        (d / "pactl").write_text("#!/bin/sh\nexit 127\n")
        (d / "pactl").chmod(0o755)
        out = io.StringIO()
        with mock.patch.dict(os.environ, env), contextlib.redirect_stdout(out), \
                mock.patch.object(acc, "env_problems", lambda: []):
            self.assertEqual(acc.main(["--dir", str(home / "acc"), "audio-defaults", "record"]),
                             2)
        self.assertEqual(out.getvalue(), "UNKNOWN: pactl get-default-sink: exit 127\n")
        self.assertFalse((home / "acc" / "audio-defaults.json").exists())
        (d / "pactl").write_text("#!/bin/sh\nexec sleep 5\n")
        with mock.patch.dict(os.environ, env):
            code, _, err = acc.run("pactl", "get-default-sink", timeout=0.5)
        self.assertIsNone(code)
        self.assertIn("timed out", err)
        (d / "pactl").unlink()  # missing: the tripwire answers (exit 97), never the PC's pactl
        with mock.patch.dict(os.environ, env):
            self.assertEqual(acc.run("pactl", "info")[0], TRIP_EXIT)
        hits = trip_hits()
        self.assertEqual(hits[-1], ["pactl", "info"])
        (Path(TRIP) / "hits.log").write_text("".join(
            "\x1f".join(h) + "\n" for h in hits[:-1]))


PREFIX_WA = "python3 tools/acc.py --dir ~/lantern-acceptance-audio "
WAIT_FREE_WA = PREFIX_WA + "wait-free --serial ZD222LMDFV --busy busy.json -- "


def wa_sheet():
    text = (HERE.parent / "docs/HANDOFF.md").read_text()
    return text[text.index("### Window audio device acceptance"):
                text.index("### Plan 8b device acceptance")]


def wa_steps(sheet):
    parts = re.split(r"(?m)^(W\d)\. ", sheet)
    return {parts[i]: parts[i + 1] for i in range(1, len(parts), 2)}


def wa_lines(text):
    return [l.strip() for b in plan8a_blocks(text) for l in b.splitlines() if l.strip()]


def wa_argv(line):
    return shlex.split(line[len(PREFIX_WA):])


class WindowAudioSheetTests(unittest.TestCase):
    """The window audio run sheet in HANDOFF (§9 of the acceptance rules) and its runs in the
    fake world, Motorola only (the Xiaomi off-limits)."""

    def setUp(self):
        for name, v in (("WATCH_EVERY", 0.0), ("CALL_TAIL", 0.0), ("FREE_EVERY", 0.0)):
            p = mock.patch.object(acc, name, v)
            p.start()
            self.addCleanup(p.stop)

    def test_every_command_parses_uses_its_own_directory_and_goes_through_the_tool(self):
        lines = wa_lines(wa_sheet())
        self.assertGreater(len(lines), 30)
        ap = acc.parser()
        for l in lines:
            self.assertTrue(l.startswith(PREFIX_WA), l)
            argv = wa_argv(l)
            with contextlib.redirect_stderr(io.StringIO()):
                try:
                    a = ap.parse_args(argv)
                except SystemExit:
                    self.fail(f"the sheet's `{l}` does not parse")
            if argv[0] == "wait-free":
                inner = a.argv[1:] if a.argv[:1] == ["--"] else a.argv
                self.assertTrue(inner[:3] == ["python3", "tools/acc.py", "--dir"]
                                or inner[:2] == ["sh", "-c"], l)
                if inner[0] == "python3":
                    self.assertEqual(inner[3], "~/lantern-acceptance-audio", l)
                    with contextlib.redirect_stderr(io.StringIO()):
                        ap.parse_args(inner[4:])
            for bad in ("journalctl", "kill-server", "start-server", "adb reconnect", "reboot",
                        "bt-call", "scopin", "mcp open_app", "lantern-acceptance-8",
                        "~/lantern-acceptance ", "pactl load-module", "set-default"):
                self.assertNotIn(bad, l)
        # no package of his anywhere in the sheet (the call app only from call-app.txt)
        self.assertEqual(re.findall(r"\b(?:com|org|net)\.[a-z]\w*\.\w+", wa_sheet()), [])

    def test_every_motorola_session_change_goes_through_wait_free(self):
        steps = wa_steps(wa_sheet())
        self.assertEqual(list(steps), [f"W{i}" for i in range(10)])
        for w_, text in steps.items():
            for l in wa_lines(text):
                touches = ("build.py install" in l or "lantern open" in l
                           or "systemctl --user start" in l
                           or "device_test.py" in l and "ZD222LMDFV" in l)
                if touches:
                    self.assertTrue(l.startswith(WAIT_FREE_WA), (w_, l))
        # M6: one wait-free per item, each item alone, in order
        w4 = [l for l in wa_lines(steps["W4"]) if "device_test.py" in l]
        self.assertEqual(w4, [WAIT_FREE_WA + PREFIX_WA + f"run --log item{n}.log -- env "
                              f"LANTERN_SERIAL=ZD222LMDFV python3 -u tools/device_test.py --only {n}"
                              for n in range(55, 61)])
        # W3 (the Xiaomi) is kept but not run; no other step names the Xiaomi (M8: no connect)
        for w_, text in steps.items():
            if w_ != "W3":
                self.assertNotIn("20e9318", " ".join(wa_lines(text)), w_)
        w1, w7 = wa_lines(steps["W1"]), wa_lines(steps["W7"])
        # I3: every W7 line that changes the Motorola's session goes through wait-free, and the
        # Quit is clicked right after a wait-free line
        for l in w7:
            if wa_argv(l)[0] in ("restore-flags", "reconnect", "connect") or "systemctl" in l:
                self.assertTrue(l.startswith(WAIT_FREE_WA), l)
        self.assertIn(WAIT_FREE_WA + PREFIX_WA + "restore-flags", w7)
        self.assertIn(WAIT_FREE_WA + PREFIX_WA + "reconnect", w7)
        quit_at = steps["W7"].index("**Quit**")
        before = wa_lines(steps["W7"][:quit_at])
        self.assertEqual(before[-1], WAIT_FREE_WA + PREFIX_WA + "phones")
        # M7: lanternd is started only when W1 found it running
        w7t = " ".join(steps["W7"].split())
        self.assertLess(w7t.index("only if W1's `record-pc` said lanternd `active`"),
                        w7t.index("systemctl --user start lanternd"))
        self.assertIn(PREFIX_WA + "audio-defaults record", w1)
        self.assertIn(PREFIX_WA + "audio-defaults check", w7)
        self.assertIn(PREFIX_WA + "audio-leftovers --serial ZD222LMDFV", w7)
        self.assertIn(PREFIX_WA + "toml", w7)

    def test_w5_judges_the_open_only_after_its_free_twice_line(self):
        """A-N1: the open runs behind wait-free while the watch already prints `sound=none
        mic=none`; the sheet judges the open only after the open's own FREE twice line, with a
        30 s deadline, and the open's line comes before the watch's."""
        w5 = wa_steps(wa_sheet())["W5"]
        lines = wa_lines(w5)
        open_at = next(i for i, l in enumerate(lines) if "lantern open" in l)
        watch_at = next(i for i, l in enumerate(lines) if wa_argv(l)[0] == "audio-watch")
        self.assertLess(open_at, watch_at)
        t = " ".join(w5.split())
        self.assertLess(t.index("audio-watch --serial"), t.index("**The open worked**"))
        bullet = t[t.index("**The open worked**"):]
        bullet = bullet[:bullet.index("Tell him")]
        self.assertIn("judged only after the open's own `FREE twice …` line has appeared", bullet)
        self.assertIn("within 30 s after that line", bullet)
        self.assertIn("one of the allowed words, `pending`, `on`, `off`, `unavailable` or "
                      "`undecided`", bullet)
        self.assertIn("`?` means `lantern status` could not be read: not proven", bullet)
        self.assertNotIn("other than `none`", bullet)
        self.assertLess(bullet.index("FREE twice"),
                        bullet.index("Still `sound=none mic=none` (or only `?`) 30 s"))
        self.assertNotIn("first rows", bullet)

    def test_w6_closes_the_call_window_and_reads_no_player_before_measuring(self):
        """m1: a window's player stays alive once it has played and audio_leak refuses any
        lantern-sound-* player: W6 closes W5's call window and reads the leftovers (none left)
        before the measurement."""
        w6 = wa_steps(wa_sheet())["W6"]
        t = " ".join(w6.split())
        lines = wa_lines(w6)
        leftovers = lines.index(PREFIX_WA + "audio-leftovers --serial ZD222LMDFV")
        measure = next(i for i, l in enumerate(lines) if "audio_leak.py measure" in l)
        self.assertLess(leftovers, measure)
        self.assertLess(t.index("**First W5's call window is closed**"), t.index("```sh"))
        self.assertIn("must say `none left` (no `lantern-sound-…` player", t)

    def test_the_sheet_states_its_costs_rules_and_unverified_facts(self):
        sheet = " ".join(wa_sheet().split())
        for words in ("not run in this acceptance (Xiaomi off-limits)",
                      "the Motorola only; the Xiaomi is off-limits",
                      "Each of items 55–60 restarts lanternd at its start and at its end",
                      "every Lantern window closes (his work window on the Motorola too)",
                      "If you stop before the end", "The approval gate",
                      "No PIN is typed by this sheet", "Is the Motorola free for about 10 minutes?",
                      "External prerequisite, his word on a clarify card, not scripted here",
                      "`bt-call-mode on` and Bluetooth on", "`acc.py` never runs it",
                      "Lantern's code never reads, starts, stops or deletes any of it",
                      "`RECORDING_SEEN no`: stop, do not accept",
                      "B3 and \"open the PC microphone while the window is open\"",
                      "Android answers `-1` for any failed registration, not only for no room",
                      "`setLooper` on the audio policy included", "PASS:** `echo_cancel` stays on",
                      "FAIL** or **CANNOT_START:** a one-line follow-up commit",
                      "**NO_LEAK** or no measurement: the default stays open",
                      "linked only to the suite's test sink",
                      "W56's go-ahead", "W56's pin is the found state",
                      "would have both carrying its audio",
                      "From the install on (step W2), any > app you open in a Lantern window "
                      "plays on the PC and uses the PC's default microphone while it > records",
                      "if he keeps using call apps in Lantern windows over Bluetooth, he unticks",
                      "default: as found", "The final report to him comes after W8",
                      "it closes at W6's start or W7's Quit", "**The open worked**",
                      "a tray change made during an item is undone",
                      "The Xiaomi is not touched tonight",
                      "each item's cleanup puts settings.toml back to the bytes it found at the "
                      "item's start (a tray change he makes mid-item is reverted)",
                      "The install's and the suite's restarts run inside their own child "
                      "processes",
                      "`rec` (his OBS recorder", "never typed into an argument",
                      "nothing in the repository names its contents"):
            self.assertIn(words, sheet)
        self.assertFalse("@@" in (HERE.parent / "docs/HANDOFF.md").read_text(),
                         "a placeholder is left in HANDOFF")

    def test_readme_and_design_say_what_the_build_changed(self):
        readme = " ".join((HERE.parent / "README.md").read_text().split())
        for words in ("## Window audio", "has no effect at all",
                      "A change applies the next time a microphone opens, not to one already open",
                      "**Its default depends on a measurement still to be made at this PC**",
                      "FAIL or CANNOT_START sets the default off", "NO_LEAK or no measurement",
                      "Five windows per phone have PC audio", "A system app's sound stays on the phone",
                      "The phone's volume keys do nothing",
                      "restarts lanternd at its start and at its end",
                      "A failed PC player or microphone is restarted at most once a minute",
                      "What is never logged"):
            self.assertIn(words, readme)
        design = (HERE.parent / "docs/superpowers/specs/"
                  "2026-11-27-lantern-window-audio-design.md").read_text()
        amend = design[design.index("## Amendments from the build"):]
        self.assertEqual(re.findall(r"(?m)^(\d+)\. ", amend), [str(i) for i in range(1, 20)])

    # The sheet end to end in the fake world, its own lines in its order (W3 skipped: not run).
    def run_sheet(self, w):
        steps = wa_steps(wa_sheet())
        log = []
        w.dir = w.home / "lantern-acceptance-audio"

        def acc_(argv):
            rc, out = w.acc(*argv)
            log.append((" ".join(argv), rc, out))
            return rc, out

        def exec_command(argv):
            if argv[:2] == ["python3", "tools/acc.py"]:
                return acc.main(["--dir", str(w.dir), *argv[4:]])
            r = subprocess.run(argv, env=dict(os.environ, HOME=str(w.home), PATH=safe_path(w.bin),
                                             FAKE_WORLD=str(w.world)),
                               capture_output=True, text=True, timeout=30)
            return r.returncode
        p = mock.patch.object(acc, "exec_command", exec_command)
        p.start()
        self.addCleanup(p.stop)
        found = {}
        w.found = found
        for step in ("W1", "W2", "W4", "W5", "W6", "W7"):
            for l in wa_lines(steps[step]):
                argv = wa_argv(l)
                if argv[:1] == ["wait-down"]:
                    w.quit()  # THE OPERATOR CLICKS QUIT
                if argv[:1] == ["audio-watch"]:  # HE MAKES THE TEAMS TEST CALL
                    w.update(lambda d: d["phones"][M].update(audio_seq=[
                        audio_tick(), CALL, CALL, audio_tick()]))
                rc, out = acc_(argv)
                if step == "W1" and argv == ["record-pc"]:
                    found["active"] = "lanternd active" in out
                    found["env"] = out.splitlines()[-1]
            if step == "W1":  # the operator's file tool, from its notes
                (w.dir / "call-app.txt").write_text(CALL_APP + "\n")
                (w.dir / "busy.json").write_text(json.dumps({
                    "lock_file": str(w.home / ".hermes/state/tcs_login.lock"),
                    "pattern": "[t]cs_(mail|login|timesheet)\\.py|[b]ridge_run\\.py"}))
        return log

    def check(self, w, log):
        last = {}
        for cmd, rc, out in log:
            last[cmd] = (rc, out)
            self.assertNotIn("Traceback", out, cmd)
            self.assertNotIn(CALL_APP, out, cmd)
            self.assertFalse(out.startswith(("UNKNOWN", "REFUSED", "BAD ENV")), (cmd, out))
        self.assertEqual(last["choices"][0], 0, last["choices"][1])
        self.assertIn(f"{M}: AS FOUND", last["choices"][1])
        self.assertEqual(last["unit"][0], 0, last["unit"][1])
        self.assertEqual(last["audio-defaults check"], (0, "defaults same\n"))
        self.assertEqual(last[f"audio-leftovers --serial {M}"][1].splitlines()[-1], "none left")
        self.assertEqual(last["toml"][0], 0)
        # every env read after W1 shows what W1 found (W56's pin kept, or nothing)
        for cmd, rc, out in log:
            if cmd == "env":
                self.assertEqual(out.splitlines()[-1], w.found["env"].split(" (")[0])
        watch = [o for c, r, o in log if c.startswith("audio-watch")][0]
        self.assertEqual(watch.splitlines()[-3:], ["CALL_SEEN yes", "ONLY_SUBMIX yes",
                                                   "RECORDING_SEEN yes"])
        for c in w.calls():
            if CALL_APP in " ".join(c["argv"]):  # only his own open, from the file
                self.assertEqual((c["tool"], c["argv"][0]), ("lantern", "open"), c)
            if c["tool"].startswith("adb"):
                self.assertNotIn(X, c["argv"], c)  # nothing on the Xiaomi
        return last

    def test_the_sheet_xiaomi_live_motorola_waiting_ends_as_found(self):
        with World(two_phones()) as w:
            w.record(X, live=True)
            w.fake("start", X)
            w.record(M)
            log = self.run_sheet(w)
            last = self.check(w, log)
            self.assertIn(f"{M}: AS FOUND: step 1 waiting", last["choices"][1])
            self.assertFalse(any(c.startswith("connect") for c, r, o in log))  # M8

    def test_the_sheet_starting_pinned_keeps_w56s_pin(self):
        """I2: W56's pin (LANTERN_SERIAL=the Motorola) found at W1 is the found state: recorded,
        never refused as a leftover, and every env read to the end shows it."""
        with World(two_phones()) as w:
            w.record(M, live=True)
            w.fake("start", M)
            w.update(lambda d: d["env"].update(LANTERN_SERIAL=M))
            log = self.run_sheet(w)
            rpc = [o for c, r, o in log if c == "record-pc"][0]
            self.assertEqual(rpc.splitlines()[-1].split(" (")[0], f"SET: LANTERN_SERIAL={M}")
            last = self.check(w, log)
            self.assertIn(f"{M}: AS FOUND: step 1 live", last["choices"][1])
            self.assertEqual(last["env"], (1, f"SET: LANTERN_SERIAL={M}\n"))
            self.assertEqual(w.load()["env"], {"LANTERN_SERIAL": M})

    def test_the_sheet_both_live_ends_as_found(self):
        with World(two_phones()) as w:
            for s in (X, M):
                w.record(s, live=True)
                w.fake("start", s)
            log = self.run_sheet(w)
            last = self.check(w, log)
            self.assertIn(f"{M}: AS FOUND: step 1 live", last["choices"][1])
            # no word from him: the Xiaomi stays disconnected, never connected by the sheet
            self.assertNotIn(f"connect {X}", [c for c, r, o in log])
            self.assertFalse(w.flags(X)["live"])


A11Y_DUMP_FOR_TESTS = None  # set below from the fake world's dump


def _a11y_dump():
    ns = {"__name__": "fakeworld_dump"}
    src = FAKEWORLD[FAKEWORLD.index("A11Y_DUMP = "):FAKEWORLD.index("def phone(")]
    exec(src, ns)
    return ns["A11Y_DUMP"]


A11Y_DUMP_FOR_TESTS = _a11y_dump()


class SubreaperFailureTests(unittest.TestCase):
    """Finite fault proof of the actual lifecycle case, not of its backstop."""

    def test_prior_flag_and_owned_children_survive_finite_exception_paths(self):
        import ctypes
        import signal
        libc = ctypes.CDLL(None, use_errno=True)
        flag = ctypes.c_int()
        self.assertEqual(libc.prctl(37, ctypes.byref(flag), 0, 0, 0), 0)
        caller_flag = flag.value
        child_file = Path(f"/proc/self/task/{os.getpid()}/children")
        real_read, real_wait, real_kill = Path.read_text, os.waitpid, os.kill
        lifecycle = AccTests.test_hung_fixture_leaves_no_adopted_descendants
        owner_type = AccTests

        def get_flag():
            current = ctypes.c_int()
            self.assertEqual(libc.prctl(37, ctypes.byref(current), 0, 0, 0), 0)
            return current.value

        def leaves(error):
            return [leaf for item in getattr(error, "exceptions", ()) for leaf in leaves(item)] \
                if isinstance(error, BaseExceptionGroup) else [error]

        for prior in (0, 1):
            for mode in ("construct", "assertion", "fact", "cleanup", "cleanup_false", "read", "wait",
                         "kill", "reap", "interrupt", "race"):
                with self.subTest(prior=prior, mode=mode):
                    self.assertEqual(real_read(child_file).split(), [])
                    spawned, errors = [], []
                    state = {"armed": False, "reads": 0, "injected": False}

                    class Case:
                        def test_a_missing_or_hung_tool_is_a_word_not_a_traceback(inner):
                            for _ in range(2):
                                spawned.append(subprocess.Popen(
                                    [PYTHON, "-c", "import time; time.sleep(30)"],
                                    stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                    stderr=subprocess.DEVNULL))
                            state["armed"] = True

                        def doCleanups(inner):
                            if mode == "cleanup":
                                raise RuntimeError("cleanup-fault")
                            if mode == "cleanup_false":
                                real_case = unittest.TestCase()
                                def fail_cleanup():
                                    raise RuntimeError("cleanup-false-fault")
                                real_case.addCleanup(fail_cleanup)
                                return real_case.doCleanups()

                    def construct(*args):
                        if mode == "construct":
                            raise RuntimeError("construct-fault")
                        return Case()

                    def read(path, *args, **kwargs):
                        if state["armed"] and path == child_file:
                            state["reads"] += 1
                            if state["reads"] == 2 and mode in ("read", "interrupt"):
                                state["injected"] = True
                                if mode == "interrupt":
                                    raise KeyboardInterrupt("interrupt-fault")
                                raise OSError("read-fault")
                        if state["armed"] and path.name == "comm" and mode == "fact":
                            raise OSError("fact-fault")
                        return real_read(path, *args, **kwargs)

                    def wait(pid, options):
                        if pid in {p.pid for p in spawned} and not state["injected"]:
                            if mode == "wait" or (mode == "reap" and options == 0):
                                state["injected"] = True
                                raise InterruptedError(mode + "-fault")
                        return real_wait(pid, options)

                    def kill(pid, sig):
                        self.assertIn(pid, {p.pid for p in spawned})
                        if not state["injected"] and mode in ("kill", "race"):
                            state["injected"] = True
                            if mode == "race":
                                real_kill(pid, sig)
                                real_wait(pid, 0)
                                raise ProcessLookupError("race-fault")
                            raise OSError("kill-fault")
                        return real_kill(pid, sig)

                    try:
                        self.assertEqual(libc.prctl(36, prior, 0, 0, 0), 0)
                        with mock.patch(__name__ + ".AccTests", side_effect=construct), \
                                mock.patch.object(Path, "read_text", read), \
                                mock.patch.object(os, "waitpid", wait), \
                                mock.patch.object(os, "kill", kill):
                            try:
                                lifecycle(owner_type("test_hung_fixture_leaves_no_adopted_descendants"))
                            except BaseException as error:
                                errors = leaves(error)
                        observed_flag = get_flag()
                        remaining = [int(p) for p in real_read(child_file).split()]
                        messages = [f"{type(e).__name__}: {e}" for e in errors]
                        print("LIFECYCLE_PROBE " + json.dumps({"prior": prior, "mode": mode,
                              "flag_before_backstop": observed_flag,
                              "children_before_backstop": remaining, "errors": messages}), flush=True)
                        self.assertEqual(observed_flag, prior, messages)
                        self.assertEqual(remaining, [], messages)
                        self.assertTrue(errors, "a fixture/cleanup failure became success")
                        if mode not in ("construct", "fact"):
                            self.assertTrue(any(isinstance(e, AssertionError) for e in errors), messages)
                        if mode == "cleanup_false":
                            self.assertTrue(any("nested case cleanups failed" in str(e)
                                                for e in errors), messages)
                        elif mode not in ("assertion", "race"):
                            self.assertTrue(any(mode + "-fault" in str(e) for e in errors), messages)
                    finally:
                        # Independent backstop is AFTER the flag/lifetime assertions.
                        # Only the two exact children created above are eligible.
                        reaped = []
                        for process in spawned:
                            if str(process.pid) in real_read(child_file).split():
                                try:
                                    real_kill(process.pid, signal.SIGKILL)
                                except ProcessLookupError:
                                    pass
                                real_wait(process.pid, 0)
                                reaped.append(process.pid)
                            process.poll()  # release Popen bookkeeping after the real waitpid paths
                        self.assertEqual(libc.prctl(36, caller_flag, 0, 0, 0), 0)
                        self.assertEqual(real_read(child_file).split(), [])
                        print("LIFECYCLE_BACKSTOP " + json.dumps({"mode": mode, "prior": prior,
                              "reaped": reaped, "remaining": [], "flag": get_flag()}), flush=True)


class SubreaperBoundaryTests(unittest.TestCase):
    """Real flag changes, synchronous faults, zero children or OS signals."""

    def check_boundary(self, phase):
        import ctypes
        import types
        libc = ctypes.CDLL(None, use_errno=True)
        children = Path(f"/proc/self/task/{os.getpid()}/children")

        def flag():
            value = ctypes.c_int()
            self.assertEqual(libc.prctl(37, ctypes.byref(value), 0, 0, 0), 0)
            return value.value

        caller = flag()
        for prior in (0, 1):
            for mode in ("return", "assertion"):
                with self.subTest(phase=phase, prior=prior, mode=mode):
                    state = {"armed": False, "injected": 0, "transitions": []}
                    target_type, name = ((AccTests, "test_hung_fixture_leaves_no_adopted_descendants")
                                         if phase == "lifecycle" else
                                         (SubreaperFailureTests,
                                          "test_prior_flag_and_owned_children_survive_finite_exception_paths"))
                    owner = target_type(name)
                    real_assert = owner.assertEqual
                    error = None

                    def prctl(operation, *args):
                        result = libc.prctl(operation, *args)
                        if operation == 36:
                            state["transitions"].append({"set": args[0], "actual": flag(),
                                                         "rc": result})
                            if state["injected"] == 0 and not state["armed"]:
                                state["armed"] = True
                                if mode == "return":
                                    state["injected"] += 1
                                    raise KeyboardInterrupt("successful-acquisition-return-fault")
                        return result

                    def assertion(*args, **kwargs):
                        if state["armed"] and state["injected"] == 0:
                            state["injected"] += 1
                            raise AssertionError("successful-acquisition-assertion-fault")
                        return real_assert(*args, **kwargs)

                    # Protect this proof's own real setup before evaluating it.
                    try:
                        self.assertEqual(libc.prctl(36, prior, 0, 0, 0), 0)
                        self.assertEqual(children.read_text().split(), [])
                        with mock.patch.object(ctypes, "CDLL", return_value=types.SimpleNamespace(
                                prctl=prctl)), mock.patch.object(owner, "assertEqual", assertion), \
                                mock.patch.object(subprocess, "Popen", side_effect=AssertionError(
                                    "boundary probe must not spawn children")), \
                                mock.patch.object(os, "kill", side_effect=AssertionError(
                                    "boundary probe must not send OS signals")):
                            try:
                                getattr(owner, name)()
                            except BaseException as caught:
                                error = caught
                        observed = flag()
                        inventory = children.read_text().split()
                        print("BOUNDARY_PROBE " + json.dumps({"phase": phase, "prior": prior,
                              "mode": mode, "transitions": state["transitions"],
                              "injected": state["injected"], "flag_before_backstop": observed,
                              "children_before_backstop": inventory,
                              "error": None if error is None else type(error).__name__ + ": " + str(error)}),
                              flush=True)
                        self.assertEqual(state["injected"], 1)
                        self.assertTrue(state["transitions"])
                        self.assertEqual(state["transitions"][0]["rc"], 0)
                        self.assertEqual(observed, prior, "successful acquisition escaped restoration")
                        self.assertEqual(inventory, [])
                        self.assertIsInstance(error, KeyboardInterrupt if mode == "return" else AssertionError)
                        self.assertIn("successful-acquisition-" + mode + "-fault", str(error))
                    finally:
                        # Independent backstop, AFTER behavior observations/assertions.
                        self.assertEqual(libc.prctl(36, caller, 0, 0, 0), 0)
                        self.assertEqual(children.read_text().split(), [])
                        print("BOUNDARY_BACKSTOP " + json.dumps({"phase": phase, "prior": prior,
                              "mode": mode, "flag": flag(), "remaining": []}), flush=True)

    def test_lifecycle_successful_acquisition_is_already_guarded(self):
        self.check_boundary("lifecycle")

    def test_failure_proof_prior_setup_is_already_guarded(self):
        self.check_boundary("proof")


if __name__ == "__main__":
    unittest.main()
