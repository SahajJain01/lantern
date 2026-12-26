#!/usr/bin/env python3
"""Self-tests of tools/device_test.py's pure parts. No phone, adb, lanternd or desktop tool runs:
the module is imported with TMPDIR in a scratch dir (its LOG_DIR lands there) and its `sh` and
its subprocess run/Popen are replaced by ones that fail the test. HOME, every XDG dir and
both buses are isolated before import; unexpected tools on PATH hit a failing tripwire.

    TMPDIR=$(mktemp -d) python3 -m unittest tools/test_device_test.py -v
"""
import contextlib
import importlib.util
import io
import os
from pathlib import Path
import json
import re
import shutil
import subprocess
import sys
import tempfile
import time
import types
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
SCRATCH = tempfile.mkdtemp(prefix="lantern-device-selftest-")
# The fake `lantern`s' interpreter: this process's own binary. Not sys.executable: Python started
# without PATH (`env -i python3 ...`) leaves that empty, and an empty `#!` line can't start.
PYTHON = os.path.realpath("/proc/self/exe")


def _load(env_over=None):
    """A fresh device_test module, imported with TMPDIR in SCRATCH (and `env_over` applied:
    a None value removes the variable) and the environment put back afterwards."""
    over = dict(env_over or {}, TMPDIR=SCRATCH)
    saved = {k: os.environ.get(k) for k in over}
    for k, v in over.items():
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v
    tempfile.tempdir = None  # re-read TMPDIR
    try:
        spec = importlib.util.spec_from_file_location("device_test", HERE / "device_test.py")
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
    finally:
        for k, v in saved.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        tempfile.tempdir = None
    _seal(mod)
    return mod


def _no_subprocess(*args, **kwargs):
    raise AssertionError(f"a self-test reached a subprocess: {args}")


def _seal(mod):
    """Every door to a subprocess in `mod` fails the test: its `sh`, and a private copy of the
    subprocess module whose run/Popen/call/check_* raise (the real module is left alone)."""
    proxy = types.ModuleType("subprocess")
    proxy.__dict__.update(subprocess.__dict__)
    for name in ("run", "Popen", "call", "check_call", "check_output", "getoutput",
                 "getstatusoutput"):
        setattr(proxy, name, _no_subprocess)
    mod.subprocess = proxy
    mod.sh = _no_subprocess


# The LANTERN_ variables device_test.py reads (found in its source, so a new one is covered) are
# taken out of this process while the module's tests run: a shell that pins, say, LANTERN_SERIAL
# for a phone run would otherwise change what the self-tests see. A test may still set one
# through `_load`'s env_over. tearDownModule puts them back.
TOOL_VARS = sorted(set(re.findall(
    r"""os\.environ(?:\.get\(|\[)["'](LANTERN_[A-Z0-9_]+)["']""",
    (HERE / "device_test.py").read_text())))
_saved_tool_vars = {var: os.environ.pop(var) for var in TOOL_VARS if var in os.environ}

# Own isolation even when unittest starts without HOME/PATH. Install it before
# importing device_test or allowing any fixture child to start, not just in setUpModule.
XDG = {var: os.path.join(SCRATCH, var.lower()) for var in
       ("HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME",
        "XDG_CACHE_HOME", "XDG_RUNTIME_DIR")}
ISOLATED_ENV = dict(XDG,
                    DBUS_SESSION_BUS_ADDRESS=f"unix:path={SCRATCH}/dead-session",
                    DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={SCRATCH}/dead-system")
TRIP_TOOLS = ("adb", "systemctl", "systemd-run", "lantern", "busctl", "loginctl",
              "journalctl", "qdbus6", "qdbus", "gdbus", "dbus-send", "kbuildsycoca6",
              "notify-send", "kdialog", "pactl", "pw-cat", "pw-record", "pw-play",
              "pw-link", "parec", "paplay", "scrcpy", "spectacle", "ydotool",
              "xdotool", "kwin_wayland", "kwriteconfig6")
TRIP_DIR = Path(SCRATCH) / "tripwire"
TRIP_MARKER = Path(SCRATCH) / "unexpected-tools.jsonl"
TRIP_DIR.mkdir(mode=0o700)
for _tool in TRIP_TOOLS:
    _path = TRIP_DIR / _tool
    _path.write_text(f"#!{PYTHON}\nimport json, sys\n"
                     f"with open({str(TRIP_MARKER)!r}, 'a') as f: "
                     "f.write(json.dumps(sys.argv) + '\\n')\nraise SystemExit(97)\n")
    _path.chmod(0o700)
ISOLATED_ENV["PATH"] = str(TRIP_DIR) + os.pathsep + os.environ.get("PATH", os.defpath)
_saved_xdg = {var: os.environ.get(var) for var in ISOLATED_ENV}
for _var, _directory in XDG.items():
    os.makedirs(_directory, mode=0o700, exist_ok=True)
os.environ.update(ISOLATED_ENV)
dt = _load()


def setUpModule():
    """Isolation is already active at import, including before the first child exec."""


def tearDownModule():
    hits = TRIP_MARKER.read_text() if TRIP_MARKER.exists() else ""
    for var, v in _saved_xdg.items():
        if v is None:
            os.environ.pop(var, None)
        else:
            os.environ[var] = v
    os.environ.update(_saved_tool_vars)
    shutil.rmtree(SCRATCH, ignore_errors=True)
    if hits:
        raise AssertionError(f"self-test reached unexpected tools: {hits}")


class patched:
    """Sets module attributes for a `with` block and puts them back."""

    def __init__(self, mod, **attrs):
        self.mod, self.attrs, self.saved = mod, attrs, {}

    def __enter__(self):
        for k, v in self.attrs.items():
            self.saved[k] = getattr(self.mod, k)
            setattr(self.mod, k, v)
        return self

    def __exit__(self, *exc):
        for k, v in self.saved.items():
            setattr(self.mod, k, v)
        return False


@contextlib.contextmanager
def suite_process():
    """What the suite's cleanup changes in the process (SIGTERM/SIGHUP handlers, sys.stdout,
    sys.stderr) is put back after the block, whatever the block did."""
    import signal
    saved = {s: signal.getsignal(s) for s in (signal.SIGTERM, signal.SIGHUP)}
    out, err = sys.stdout, sys.stderr
    held = {k: getattr(dt, k, None) for k in ("CLEANUP_DEPTH", "HELD_SIGNAL")}
    try:
        yield
    finally:
        sys.stdout, sys.stderr = out, err
        for s, h in saved.items():
            signal.signal(s, h)
        for k, v in held.items():  # the module's counter and slot as they were
            setattr(dt, k, v)


class BrokenStream(io.StringIO):
    """A stdout/stderr whose reader is gone (a closed terminal, a dead `tee`): every write
    and flush raises BrokenPipeError while `closed_pipe` is set."""

    def __init__(self, closed=True):
        super().__init__()
        self.closed_pipe = closed
        self.failures = 0

    def write(self, s):
        if self.closed_pipe:
            self.failures += 1
            raise BrokenPipeError(32, "Broken pipe")
        return super().write(s)

    def flush(self):
        if self.closed_pipe:
            self.failures += 1
            raise BrokenPipeError(32, "Broken pipe")


def fake_proc(procs):
    """A scratch /proc: {pid: (uid, argv)}; a pid whose value is None is a process that exited
    between the listing and the read (its directory is empty)."""
    root = Path(tempfile.mkdtemp(prefix="proc-", dir=SCRATCH))
    (root / "self").mkdir()
    for pid, entry in procs.items():
        d = root / str(pid)
        d.mkdir()
        if entry is None:
            continue
        uid, argv = entry
        (d / "status").write_text(f"Name:\tx\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n")
        (d / "cmdline").write_bytes(b"".join(a.encode() + b"\0" for a in argv))
    return root


def released_state(**over):
    st = {"panel": "Off", "wakefulness": "Asleep", "displays": ["0"], "forwards": [],
          "helper_pids": []}
    st.update(over)
    return st


class DeviceTestSelfTests(unittest.TestCase):
    def test_module_isolates_missing_and_inherited_environment_before_first_exec(self):
        # Removing any HOME/cache/runtime/dead-bus setup must fail here, even when
        # the outer runner supplied safe values. Import/setup do not spawn children.
        keys = ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME",
                "XDG_CACHE_HOME", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS",
                "DBUS_SYSTEM_BUS_ADDRESS")
        for inherited in (False, True):
            with self.subTest(inherited=inherited):
                env = dict(os.environ)
                for key in keys:
                    env.pop(key, None)
                if inherited:
                    env.update({key: str(Path(SCRATCH) / ("caller-" + key)) for key in keys})
                else:
                    env.pop("PATH", None)
                env["LANTERN_SERIAL"] = "SELFTEST_CALLER"
                with mock.patch.dict(os.environ, env, clear=True):
                    before = dict(os.environ)
                    spec = importlib.util.spec_from_file_location("isolated_selftest", __file__)
                    assert spec is not None and spec.loader is not None
                    module = importlib.util.module_from_spec(spec)
                    try:
                        spec.loader.exec_module(module)
                        self.assertNotIn("LANTERN_SERIAL", os.environ)
                        for key in keys[:6]:
                            self.assertIn(key, os.environ, f"module did not isolate {key}")
                            path = Path(os.environ[key])
                            self.assertTrue(path.is_relative_to(module.SCRATCH), (key, path))
                            self.assertTrue(path.is_dir(), (key, path))
                        self.assertEqual(Path(os.environ["XDG_RUNTIME_DIR"]).stat().st_mode & 0o777,
                                         0o700)
                        for key in keys[6:]:
                            address = os.environ[key]
                            self.assertTrue(address.startswith("unix:path="), (key, address))
                            path = Path(address.removeprefix("unix:path="))
                            self.assertTrue(path.is_relative_to(module.SCRATCH), (key, path))
                            self.assertFalse(path.exists())
                        first = Path(os.environ["PATH"].split(os.pathsep)[0])
                        self.assertTrue(first.is_relative_to(module.SCRATCH), first)
                        for name in ("adb", "systemctl", "systemd-run", "lantern", "busctl",
                                     "notify-send", "pactl", "pw-cat"):
                            self.assertTrue(os.access(first / name, os.X_OK), name)
                    finally:
                        module.tearDownModule()
                    self.assertEqual(dict(os.environ), before)

    def test_tripwire_reports_unexpected_tools_after_restoring_environment(self):
        # Catches a recorder that falls through/succeeds, or teardown ignoring hits.
        before = dict(os.environ)
        spec = importlib.util.spec_from_file_location("tripwire_selftest", __file__)
        assert spec is not None and spec.loader is not None
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        try:
            for name in module.TRIP_TOOLS:
                child = subprocess.run([str(module.TRIP_DIR / name), "--selftest-probe"],
                                       capture_output=True, text=True, timeout=30)
                self.assertEqual(child.returncode, 97, (name, child.stderr))
            hits = [json.loads(line) for line in module.TRIP_MARKER.read_text().splitlines()]
            self.assertEqual([Path(args[0]).name for args in hits], list(module.TRIP_TOOLS))
            self.assertTrue(all(args[1:] == ["--selftest-probe"] for args in hits))
        finally:
            with self.assertRaisesRegex(AssertionError, "unexpected tools"):
                module.tearDownModule()
        self.assertEqual(dict(os.environ), before)

    def test_log_dir_is_in_scratch(self):
        self.assertTrue(str(dt.LOG_DIR).startswith(SCRATCH), dt.LOG_DIR)

    def test_sealed(self):
        with self.assertRaises(AssertionError):
            dt.subprocess.run(["true"])
        with self.assertRaises(AssertionError):
            dt.subprocess.Popen(["true"])
        self.assertTrue(str(dt.settings_file()).startswith(SCRATCH), dt.settings_file())
        self.assertTrue(str(dt.devices_dir()).startswith(SCRATCH), dt.devices_dir())

    def test_released_accepts_a_sleeping_phone(self):
        self.assertTrue(dt.released(released_state()))
        self.assertTrue(dt.released(released_state(wakefulness="Dozing")))
        self.assertTrue(dt.released(released_state(panel="On", wakefulness="Awake")))
        self.assertFalse(dt.released(released_state(wakefulness="Awake")))
        self.assertFalse(dt.released(released_state(displays=["0", "12"])))
        self.assertFalse(dt.released(released_state(forwards=["x tcp:1 localabstract:lantern"])))
        self.assertFalse(dt.released(released_state(helper_pids=["123"])))

    def test_remember_row(self):
        rows = {
            100: ("My_Phone", 1),
            101: ("Locked", None),
            103: ("Remember My__Phone's PIN", 0),
            200: ("Other", 0),
            203: ("Remember Other's PIN", 1),
            303: ("Remember Third's PIN: not for a wireless connection", None),
        }
        self.assertEqual(dt.remember_row(rows, 100, "My_Phone"), (103, 0))
        self.assertEqual(dt.remember_row(rows, 200, "Other"), (203, 1))
        # Another phone's row, a refused label, a missing row: None.
        self.assertIsNone(dt.remember_row(rows, 100, "Other"))
        self.assertIsNone(dt.remember_row(rows, 200, "My_Phone"))
        self.assertIsNone(dt.remember_row(rows, 300, "Third"))
        self.assertIsNone(dt.remember_row({100: ("Phone", 1)}, 100, "Phone"))
        # A label without a toggle-state is not the checkmark row.
        self.assertIsNone(dt.remember_row({103: ("Remember Phone's PIN", None)}, 100, "Phone"))

    def test_unknown_wakefulness_is_not_released(self):
        self.assertTrue(dt.released(released_state(wakefulness="Dreaming")))
        for raw in ("?", "Unknown"):
            st = released_state(wakefulness=raw)
            self.assertFalse(dt.released(st), raw)
            self.assertTrue(any(repr(raw) in r for r in dt.held_by(st)), dt.held_by(st))
            # The panel on: the wakefulness doesn't matter.
            self.assertTrue(dt.released(dict(st, panel="On")), raw)
        self.assertEqual(dt.held_by(released_state()), [])
        self.assertIn("Asleep", dt.asleep_note(released_state()))
        self.assertEqual(dt.asleep_note(released_state(panel="On", wakefulness="Awake")), "")

    def test_wait_phone_names_why_it_is_held(self):
        st = released_state(wakefulness="Weird")
        with patched(dt, phone_state=lambda serial=None: st):
            with self.assertRaises(dt.Fail) as held:
                dt.wait_phone("phoneA released", 0.3, dt.released, "phoneA")
        self.assertIn("'Weird'", str(held.exception))

    def test_restored_uses_the_same_panel_rule(self):
        base = {"stay_on": "0", "ime": "com.x/.Ime", "imes": "com.x/.Ime"}
        saved = dict(dt.BASELINES)
        dt.BASELINES.clear()
        dt.BASELINES["phoneA"] = dict(base)
        try:
            st = released_state(stay_on="0", ime="com.x/.Ime", imes="com.x/.Ime", journal=False)
            self.assertTrue(dt.restored(st, "phoneA"))
            self.assertTrue(dt.restored(dict(st, wakefulness="Dozing"), "phoneA"))
            self.assertTrue(dt.restored(dict(st, panel="On", wakefulness="Awake"), "phoneA"))
            self.assertFalse(dt.restored(dict(st, wakefulness="Awake"), "phoneA"))
            self.assertFalse(dt.restored(dict(st, stay_on="7"), "phoneA"))
            self.assertFalse(dt.restored(dict(st, ime=dt.LANTERN_IME), "phoneA"))
            self.assertFalse(dt.restored(dict(st, journal=True), "phoneA"))
            self.assertFalse(dt.restored(dict(st, displays=["0", "3"]), "phoneA"))
        finally:
            dt.BASELINES.clear()
            dt.BASELINES.update(saved)

    def test_parse_wakefulness(self):
        self.assertEqual(dt.parse_wakefulness("  mWakefulness=Asleep\n"), "Asleep")
        dump = "x\n  mWakefulness=Dozing\n  mWakefulnessChanging=false\n"
        self.assertEqual(dt.parse_wakefulness(dump), "Dozing")
        self.assertEqual(dt.parse_wakefulness("POWER MANAGER\n  mWakefulnessChanging=false\n"), "?")
        self.assertEqual(dt.parse_wakefulness(""), "?")

    def test_pick_other(self):
        text = "List of devices attached\n20e9318\tdevice\nZD222LMDFV\tdevice\n"
        self.assertEqual(dt.pick_other(text, "20e9318"), "ZD222LMDFV")
        self.assertEqual(dt.pick_other(text + "AAA\tunauthorized\nBBB\toffline\n", "20e9318"),
                         "ZD222LMDFV")
        with self.assertRaises(dt.Fail) as none:
            dt.pick_other("List of devices attached\n20e9318\tdevice\nAAA\tunauthorized\n",
                          "20e9318")
        self.assertIn("none", str(none.exception))
        with self.assertRaises(dt.Fail) as two:
            dt.pick_other(text + "CCC\tdevice\n", "20e9318")
        self.assertIn("ZD222LMDFV", str(two.exception))
        self.assertIn("CCC", str(two.exception))

    def test_manual_plan_lists_every_step_up_front(self):
        out = dt.manual_plan(["usb_yank", "unlock_prompt"])
        text = "\n".join(out)
        pos = 0
        for name in ("usb_yank", "unlock_prompt"):
            idx = dt.ITEMS.index(name) + 1
            header = [l for l in out if f"[{idx}] {name}" in l]
            self.assertEqual(len(header), 1, out)
            at = text.index(header[0], pos)
            self.assertGreaterEqual(at, pos)
            pos = at
            for step in dt.STEPS[name]:
                at = text.index(step, pos)
                self.assertGreaterEqual(at, pos, step)
                pos = at
        self.assertEqual(dt.manual_plan(["usb_yank", "companion_linked", "unlock_prompt"]), out)
        self.assertEqual(dt.manual_plan(["companion_linked"]), [])

    def test_every_manual_item_has_steps(self):
        self.assertEqual(set(dt.STEPS), dt.MANUAL)
        for name, steps in dt.STEPS.items():
            self.assertTrue(steps and all(isinstance(s, str) and s for s in steps), name)

    def test_no_stdin_waits(self):
        text = (HERE / "device_test.py").read_text()
        self.assertFalse("input(" in text, "device_test.py waits on stdin (input()")

    def test_manual_wait_default(self):
        self.assertEqual(_load({"LANTERN_MANUAL_WAIT": None}).MANUAL_WAIT, 3600)
        self.assertEqual(_load({"LANTERN_MANUAL_WAIT": "42"}).MANUAL_WAIT, 42)

    def test_pair_items_need_pair(self):
        self.assertTrue(set(dt.PAIR) <= set(dt.ITEMS))

    def test_items_28_to_32_are_pair_items(self):
        names = dt.ITEMS[27:32]
        self.assertEqual(names, ["two_phones_live", "clipboard_fans_out",
                                 "one_phone_failure_isolated", "unplug_one_keeps_other",
                                 "lock_one_keeps_other"])
        self.assertEqual(set(names), dt.PAIR)
        self.assertEqual(dt.MANUAL & dt.PAIR, {"unplug_one_keeps_other", "lock_one_keeps_other"})
        self.assertEqual(dt.STEPS["lock_one_keeps_other"],
                         ["When 'Unlock your edge 50 pro' shows, click Enter PIN… and type "
                          "the PIN."])
        for name in dt.ITEMS:
            self.assertTrue(callable(getattr(dt.Suite, name, None)), name)

    def test_items_33_and_34(self):
        self.assertEqual(dt.ITEMS[32:34], ["replug_keeps_requested_app", "notices_close_on_quit"])
        self.assertIn("replug_keeps_requested_app", dt.MANUAL)
        self.assertNotIn("notices_close_on_quit", dt.MANUAL)
        self.assertFalse({"replug_keeps_requested_app", "notices_close_on_quit"} & dt.PAIR)
        self.assertEqual(dt.STEPS["replug_keeps_requested_app"],
                         ["Pull the Xiaomi's cable.",
                          "When 'Connect your Xiaomi 11T Pro' shows, plug the phone in.",
                          "On 'Xiaomi 11T Pro is plugged in', click Connect."])

    def test_monitor_calls_pairs_notify_with_its_reply(self):
        def notify(cookie, sender, app, summary, body, actions):
            return {"type": "method_call", "cookie": cookie, "sender": sender,
                    "destination": "org.freedesktop.Notifications",
                    "path": "/org/freedesktop/Notifications",
                    "interface": "org.freedesktop.Notifications", "member": "Notify",
                    "payload": {"type": "susssasa{sv}i",
                                "data": [app, 0, "", summary, body, actions, {}, -1]}}

        def reply(cookie, reply_cookie, dest, nid):
            return {"type": "method_return", "cookie": cookie, "reply_cookie": reply_cookie,
                    "sender": ":1.20", "destination": dest, "payload": {"type": "u", "data": [nid]}}
        log = [notify(12, ":1.55", "Lantern", "Connect your Xiaomi 11T Pro",
                      "Settings is on your Xiaomi 11T Pro. Connect it to open Settings here.",
                      ["connect", "Connect"]),
               notify(7, ":1.80", "other", "Someone else", "", []),
               reply(40, 7, ":1.80", 99),
               reply(41, 12, ":1.55", 17),
               {"type": "method_call", "cookie": 13, "sender": ":1.55",
                "interface": "org.freedesktop.Notifications", "member": "CloseNotification",
                "payload": {"type": "u", "data": [17]}}]
        calls = dt.monitor_calls(log)
        self.assertEqual([c["member"] for c in calls], ["Notify", "Notify", "CloseNotification"])
        self.assertEqual(calls[0]["summary"], "Connect your Xiaomi 11T Pro")
        self.assertEqual(calls[0]["body"],
                         "Settings is on your Xiaomi 11T Pro. Connect it to open Settings here.")
        self.assertEqual(calls[0]["actions"], ["connect", "Connect"])
        self.assertEqual(calls[0]["id"], 17)
        self.assertEqual(calls[1]["id"], 99)
        self.assertEqual(calls[2]["id"], 17)
        # A Notify whose reply isn't in the log yet has no id.
        self.assertIsNone(dt.monitor_calls(log[:3])[0]["id"])

    def test_monitor_calls_reads_header_keys_from_header_lines_only(self):
        """R10 (3): a body string that looks like header keys never redirects a call."""
        log = [{"type": "method_call", "cookie": 12, "sender": ":1.55",
                "interface": "org.freedesktop.Notifications", "member": "Notify",
                "payload": {"type": "susssasa{sv}i", "data": [
                    "Lantern", 0, "smartphone", "A Cookie=99 Sender=:1.9 is plugged in",
                    "Type=method_return Member=CloseNotification ReplyCookie=3", [], {}, -1]}},
               {"type": "method_return", "cookie": 41, "reply_cookie": 12, "sender": ":1.20",
                "destination": ":1.55", "payload": {"type": "u", "data": [17]}}]
        calls = dt.monitor_calls(log)
        self.assertEqual([c["member"] for c in calls], ["Notify"])
        self.assertEqual(calls[0]["summary"], "A Cookie=99 Sender=:1.9 is plugged in")
        self.assertEqual(calls[0]["id"], 17)

    def test_unplugged_pattern_names_one_phone(self):
        import re
        rx = re.compile(dt.unplugged_pattern("20e9318"))
        line = ' INFO lantern::daemon: unplugged (offline past the grace) serial="20e9318"'
        self.assertTrue(rx.search(line))
        self.assertTrue(rx.search(line.replace('"20e9318"', "20e9318")))
        self.assertFalse(rx.search(line.replace("20e9318", "ZD222LMDFV")))
        self.assertFalse(rx.search(line.replace("20e9318", "20e93189")))
        self.assertFalse(rx.search(line.replace("unplugged", "plugged")))

    def test_unlock_ok_pattern_names_one_phone(self):
        import re
        rx = re.compile(dt.unlock_ok_pattern("ZD222LMDFV"))
        line = ' INFO lantern::daemon::ipc: unlock result serial="ZD222LMDFV" ok=true reason=""'
        self.assertTrue(rx.search(line))
        self.assertTrue(rx.search(line.replace('"ZD222LMDFV"', "ZD222LMDFV")))
        self.assertFalse(rx.search(line.replace("ZD222LMDFV", "20e9318")))
        self.assertFalse(rx.search(line.replace("ZD222LMDFV", "ZD222LMDFV2")))
        self.assertFalse(rx.search(line.replace("ok=true", "ok=false")))

    def test_pair_cleanup_runs_every_step_in_order(self):
        ran = []

        def rec(name, fail=False):
            def fn():
                ran.append(name)
                if fail:
                    raise dt.Fail(f"{name} broke")
            return fn
        names = ["clipboard", "settings", "stop", "released", "records", "env", "ready"]
        steps = dt.pair_cleanup_steps(
            restore_clipboard=rec("clipboard"), restore_settings=rec("settings", fail=True),
            stop_daemon=rec("stop"), wait_released=rec("released"),
            restore_records=rec("records"), restore_env=rec("env"), wait_back=rec("ready"))
        self.assertEqual(len(steps), 7)
        self.assertTrue(all(isinstance(what, str) and what for what, _ in steps))
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            dt.cleanup(False, *steps)  # the item failed: step errors are only noted
        self.assertEqual(ran, names)
        self.assertIn("cleanup failed: restore settings.toml: Fail: settings broke", out.getvalue())
        ran.clear()
        with contextlib.redirect_stdout(io.StringIO()), self.assertRaises(dt.Fail):
            dt.cleanup(True, *steps)  # the item passed: the cleanup failure is raised
        self.assertEqual(ran, names)

    def test_two_phones_refuses_before_changing_anything(self):
        calls = []

        def fake_sh(*args, **kwargs):
            calls.append(args)
            if args[:2] == ("adb", "devices"):
                return f"List of devices attached\n{dt.SERIAL}\tdevice\nZZZ\tunauthorized\n"
            raise AssertionError(f"two_phones changed something before refusing: {args}")
        saved_other, saved_sh = dt.OTHER, dt.sh
        dt.OTHER, dt.sh = "ZD222LMDFV", fake_sh
        try:
            with self.assertRaises(dt.Fail) as refused:
                with dt.two_phones():
                    self.fail("entered without both phones")
        finally:
            dt.OTHER, dt.sh = saved_other, saved_sh
        self.assertIn("ZD222LMDFV", str(refused.exception))
        self.assertEqual(calls, [("adb", "devices")])

    def test_the_tools_lantern_variables_are_taken_out_for_the_whole_module(self):
        self.assertLessEqual({"LANTERN_SERIAL", "LANTERN_OTHER_SERIAL", "LANTERN_MANUAL_WAIT",
                              "LANTERN_STAY_ON_RESTORED", "LANTERN_TEST_NESTED"}, set(TOOL_VARS))
        self.assertEqual([v for v in TOOL_VARS if v in os.environ], [])
        self.assertEqual((dt.SERIAL, dt.OTHER, dt.MANUAL_WAIT), ("20e9318", None, 3600))
        self.assertEqual(_load({"LANTERN_SERIAL": "S9"}).SERIAL, "S9")  # a test may still set one

    def test_a_pinned_shell_cannot_change_a_selftest(self):
        env = dict(os.environ, LANTERN_SERIAL="ZD222LMDFV", LANTERN_OTHER_SERIAL="20e9318",
                   LANTERN_MANUAL_WAIT="1", LANTERN_STAY_ON_RESTORED="3", LANTERN_TEST_NESTED="1",
                   TMPDIR=SCRATCH, PYTHONDONTWRITEBYTECODE="1")
        r = subprocess.run([PYTHON, "-m", "unittest", "tools/test_device_test.py",
                            "-k", "test_two_phones_refuses_before_changing_anything",
                            "-k", "test_the_tools_lantern_variables_are_taken_out"],
                           cwd=HERE.parent, env=env, capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stderr[-2000:])
        self.assertIn("Ran 2 tests", r.stderr)

    def test_two_phones_refuses_the_same_phone_twice(self):
        calls = []
        with patched(dt, OTHER=dt.SERIAL, sh=lambda *a, **k: calls.append(a)):
            with self.assertRaises(dt.Fail) as refused:
                dt.two_phones()
        self.assertIn("two different phones", str(refused.exception))
        self.assertEqual(calls, [])


    def two_phones_exit(self, entered):
        """two_phones.__exit__ after a failed __enter__ (entered False) or a used one: the
        systemctl calls it made, in order."""
        calls = []

        class Env:
            def __exit__(self, *exc):
                calls.append(("env exit",))
                calls.append(("restart", dt.UNIT))

        def fake_systemctl(*args, check_rc=True):
            calls.append(args)
            return ""
        with patched(dt, OTHER="ZD222LMDFV", systemctl=fake_systemctl,
                     phone_state=lambda serial=None: released_state(),
                     wait_daemon=lambda timeout=10: {}, wait_ready=lambda timeout=10: ({}, 0)):
            pair = dt.two_phones()
            pair.entered = entered
            pair.env = Env() if entered else None
            with contextlib.redirect_stdout(io.StringIO()):
                pair.__exit__(dt.Fail, dt.Fail("step 4 broke"), None)
        return calls

    def test_two_phones_failed_enter_starts_lanternd_again(self):
        calls = self.two_phones_exit(entered=False)
        self.assertEqual(calls[0], ("stop", dt.UNIT))
        self.assertIn(calls[-1], [("start", dt.UNIT), ("restart", dt.UNIT)], calls)
        self.assertEqual(len(calls), 2, calls)

    def test_two_phones_exit_restores_the_env(self):
        calls = self.two_phones_exit(entered=True)
        self.assertEqual(calls, [("stop", dt.UNIT), ("env exit",), ("restart", dt.UNIT)])

    def wait_idle(self, states, adb_states):
        states, adb_states = iter(states), iter(adb_states)
        with patched(dt, MANUAL_WAIT=10, status=lambda: {"state": next(states)},
                     adb_state=lambda serial=None: next(adb_states)):
            with contextlib.redirect_stdout(io.StringIO()):
                return dt.wait_idle_unplugged("phoneA")

    def test_wait_idle_unplugged(self):
        self.assertGreaterEqual(self.wait_idle(["ready", "idle"], [None, None]), 0)

    def test_replug_within_the_grace_fails_at_once(self):
        with self.assertRaises(dt.Fail) as early:
            self.wait_idle(["ready", "ready", "ready"], [None, "device", "device"])
        self.assertIn("plugged back within the unplug grace; redo with the cable out at least "
                      "15 s", str(early.exception))

    def test_write_record_flags(self):
        path = dt.record_path("phoneR")
        path.unlink(missing_ok=True)
        with contextlib.redirect_stdout(io.StringIO()):
            dt.write_record_flags("phoneR", {"off": dt.ABSENT, "live": dt.ABSENT})
        self.assertFalse(path.exists(), "an all-ABSENT restore created the record")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({"off": True, "name": "x"}))
        synced = []
        real_fsync = os.fsync

        def fsync(fd):
            synced.append(fd)
            return real_fsync(fd)
        with mock.patch.object(dt.os, "fsync", fsync), \
                contextlib.redirect_stdout(io.StringIO()):
            dt.write_record_flags("phoneR", {"off": dt.ABSENT, "live": True})
        self.assertEqual(json.loads(path.read_text()), {"name": "x", "live": True})
        self.assertTrue(synced, "the temp file was not fsynced")
        self.assertEqual([p.name for p in path.parent.iterdir() if "tmp" in p.name], [])

    def test_settled_waits_for_the_adb_list(self):
        S = "S"
        self.assertFalse(dt.lanternd_settled({}, S, "device", None))
        self.assertFalse(dt.lanternd_settled({"phones": []}, S, "device", None))
        st = {"phones": [{"serial": S, "state": "unplugged", "plugged": False}]}
        self.assertFalse(dt.lanternd_settled(st, S, "device", None))
        st = {"phones": [{"serial": S, "state": "waiting", "plugged": True}]}
        self.assertTrue(dt.lanternd_settled(st, S, "device", None))

    def test_settled_waits_out_a_start(self):
        S = "S"

        def st(state):
            return {"phones": [{"serial": "X", "state": "ready", "plugged": True},
                               {"serial": S, "state": state, "plugged": True}]}
        self.assertFalse(dt.lanternd_settled(st("starting"), S, "device", S))
        for state in ("ready", "retrying", "off"):
            self.assertTrue(dt.lanternd_settled(st(state), S, "device", S), state)

    def test_settled_for_idle_phones(self):
        S = "S"
        for st in ({}, {"phones": [{"serial": S, "state": "starting", "plugged": True}]}):
            self.assertTrue(dt.lanternd_settled(st, S, "device", "OTHER"))
        for state in ("unplugged", "waiting"):
            st = {"phones": [{"serial": S, "state": state, "plugged": False}]}
            self.assertTrue(dt.lanternd_settled(st, S, None, None), state)
        st = {"phones": [{"serial": S, "state": "starting", "plugged": False}]}
        self.assertFalse(dt.lanternd_settled(st, S, "offline", None))

    def test_settle_returns_when_lanternd_is_stopped(self):
        calls = []

        def systemctl(*args, check_rc=True):
            calls.append(args)
            return "inactive\n"

        def status():
            raise AssertionError("settle read the status of a stopped lanternd")
        with patched(dt, systemctl=systemctl, status=status):
            self.assertEqual(dt.settle("S"), {})
        self.assertEqual(calls, [("is-active", dt.UNIT)])

    def test_settle_polls_until_settled(self):
        sts = iter([{}, {"phones": [{"serial": "S", "state": "starting", "plugged": True}]},
                    {"phones": [{"serial": "S", "state": "ready", "plugged": True}]}])
        with patched(dt, systemctl=lambda *a, check_rc=True: "active\n",
                     wait_daemon=lambda timeout=10: {}, status=lambda: next(sts),
                     adb_state=lambda serial=None: "device", systemd_env=lambda: {}), \
                mock.patch.object(dt.time, "sleep", lambda s: None):
            self.assertEqual(dt.settle("S")["phones"][0]["state"], "ready")
        stuck = {"phones": [{"serial": "S", "state": "starting", "plugged": True}]}
        with patched(dt, systemctl=lambda *a, check_rc=True: "active\n",
                     wait_daemon=lambda timeout=10: {}, status=lambda: stuck,
                     adb_state=lambda serial=None: "device", systemd_env=lambda: {}), \
                mock.patch.object(dt.time, "sleep", lambda s: None):
            with self.assertRaises(dt.Fail) as e:
                dt.settle("S", timeout=0)
        self.assertIn("lanternd did not settle on S within 0 s", str(e.exception))
        self.assertIn("starting", str(e.exception))

    def test_read_baseline_settles_before_serves(self):
        calls = []

        def settle(serial=None, timeout=45):
            calls.append(("settle", serial))
            return {}

        def serves(serial):
            calls.append(("serves", serial))
            return False

        def systemctl(*args, check_rc=True):
            calls.append(("systemctl",) + args)
            return ""

        def wait_phone(what, timeout, want, serial=None):
            calls.append(("wait_phone", serial))
            return released_state(stay_on="0", ime="x/.Ime", imes="x/.Ime"), 0.0
        dt.BASELINES.pop("S", None)
        try:
            with patched(dt, settle=settle, serves=serves, systemctl=systemctl,
                         wait_phone=wait_phone), contextlib.redirect_stdout(io.StringIO()):
                self.assertFalse(dt.read_baseline("S"))
        finally:
            dt.BASELINES.pop("S", None)
        self.assertEqual(calls[:2], [("settle", "S"), ("serves", "S")])

    def test_item_31_checks_the_grace(self):
        import inspect
        src = inspect.getsource(dt.Suite.unplug_one_keeps_other)
        self.assertIn("unplugged_pattern(", src)

    def run_main(self, argv, sh=_no_subprocess):
        err = io.StringIO()
        with patched(dt, sh=sh, OTHER=None), mock.patch.object(sys, "argv", argv), \
                contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            try:
                rc = dt.main()
            except SystemExit as e:
                rc = e.code
        return rc, err.getvalue()

    def test_only_with_pair_names_dropped_items(self):
        solo = next(i for i in dt.ITEMS if i not in dt.PAIR)
        rc, err = self.run_main(["device_test.py", "--pair", "--only", solo])
        self.assertEqual(rc, 2)
        self.assertIn(solo, err)
        pair = dt.ITEMS[-1]  # PAIR fills in later tasks: stand one item in for a pair item
        with patched(dt, PAIR={pair}):
            rc, err = self.run_main(["device_test.py", "--only", pair])
        self.assertEqual(rc, 2)
        self.assertIn(pair, err)

    def test_pair_without_a_second_phone_exits_cleanly(self):
        def fake_sh(*args, **kwargs):
            if args[:2] == ("adb", "devices"):
                return f"List of devices attached\n{dt.SERIAL}\tdevice\n"
            raise AssertionError(f"main went on after pick_other failed: {args}")
        rc, err = self.run_main(["device_test.py", "--pair"], sh=fake_sh)
        self.assertEqual(rc, 2)
        self.assertIn("--pair needs a second phone", err)
        self.assertNotIn("Traceback", err)


class AdbWithoutPathTests(unittest.TestCase):
    """Item 35's pure helpers (no adb, systemctl or journalctl)."""

    def test_item_35_is_last_and_automatic(self):
        self.assertEqual(dt.ITEMS[34], "adb_found_without_path")
        self.assertNotIn("adb_found_without_path", dt.MANUAL)
        self.assertNotIn("adb_found_without_path", dt.PAIR)
        self.assertTrue(callable(getattr(dt.Suite, "adb_found_without_path", None)))

    def test_preconditions(self):
        home = "/h"
        local = "/h/.local/bin/adb"
        self.assertIsNone(dt.adb_without_path_problem(lambda p: p == local, home))
        for system in ("/usr/bin/adb", "/bin/adb"):
            problem = dt.adb_without_path_problem(lambda p, s=system: p in (s, local), home)
            self.assertIn(system, problem)
        self.assertIn(local, dt.adb_without_path_problem(lambda p: False, home))

    def test_start_failure_in_journal(self):
        self.assertTrue(dt.adb_start_failed(
            "\x1b[31mERROR\x1b[0m lantern::adb: failed to start adb track-devices "
            "error=No such file or directory (os error 2)\n"))
        self.assertFalse(dt.adb_start_failed(
            "INFO lantern::adb_locate: adb found path=/home/a/.local/bin/adb source=Fallback\n"))


class KeyboardItemsTests(unittest.TestCase):
    """Items 36 and 37's pure helpers (no adb)."""

    ID = "dev.lantern.companion/.LanternIme"

    def test_items_36_and_37_are_automatic(self):
        self.assertEqual(dt.ITEMS[35:37], ["poisoned_ime_original_heals", "keyboard_change_is_logged"])
        for name in dt.ITEMS[35:37]:
            self.assertNotIn(name, dt.MANUAL)
            self.assertNotIn(name, dt.PAIR)
            self.assertTrue(callable(getattr(dt.Suite, name, None)), name)

    def test_enabled_components(self):
        self.assertEqual(dt.enabled_components("a/.A;1;2:" + self.ID + ":b/.B"), ["a/.A", self.ID, "b/.B"])
        self.assertEqual(dt.enabled_components("null"), [])
        self.assertEqual(dt.enabled_components(None), [])
        self.assertNotIn(self.ID, dt.enabled_components("a/.A:" + self.ID + "Fake"))

    def test_journal_entry(self):
        text = json.dumps({"v": 2, "entries": [
            {"ns": "global", "key": "stay_on_while_plugged_in", "orig": "0", "set": "7"},
            {"ns": "secure", "key": "enabled_input_methods", "orig": "l/.L", "set": "l/.L:" + self.ID},
            {"ns": "secure", "key": "default_input_method", "orig": None, "set": self.ID}]})
        self.assertEqual(dt.journal_entry(text, "secure", "enabled_input_methods")["orig"], "l/.L")
        self.assertIsNone(dt.journal_entry(text, "secure", "default_input_method")["orig"])
        self.assertIsNone(dt.journal_entry(text, "secure", "missing"))

    def _reselect(self, states):
        """Runs `reselect_lantern_ime("g/.G")` with phone_state returning `states` in turn; the
        adb calls it made, and the Fail it raised (or None)."""
        calls = []
        seq = iter(states)

        def fake_adb(*args, **kw):
            calls.append(args)
            return ""
        err = None
        with mock.patch.object(dt, "phone_state", lambda serial=None: next(seq)), \
                mock.patch.object(dt, "adb", fake_adb):
            try:
                dt.reselect_lantern_ime("g/.G")
            except dt.Fail as e:
                err = e
        return calls, err

    @staticmethod
    def _st(journal, pids, ime="g/.G"):
        return {"journal": journal, "helper_pids": pids, "ime": ime, "imes": "g/.G"}

    def test_item_37_reselects_the_lantern_keyboard_only_in_a_session(self):
        calls, err = self._reselect([self._st(True, ["42"]), self._st(True, ["42"], self.ID)])
        self.assertEqual(calls, [("shell", "ime", "set", self.ID)])
        self.assertIsNone(err)

    def test_item_37_never_selects_the_lantern_keyboard_without_a_session(self):
        calls, err = self._reselect([self._st(False, [])])
        self.assertEqual(calls, [])
        self.assertIsNone(err)

    def test_item_37_heals_a_lantern_keyboard_left_without_a_session(self):
        calls, err = self._reselect([self._st(False, [], self.ID)])
        self.assertEqual(calls, [("shell", "ime", "set", "g/.G")])
        self.assertIsNotNone(err)

    def test_item_37_undoes_its_pick_when_the_session_ended_meanwhile(self):
        calls, err = self._reselect([self._st(False, ["42"]), self._st(False, [], self.ID)])
        self.assertEqual(calls, [("shell", "ime", "set", self.ID), ("shell", "ime", "set", "g/.G")])
        self.assertIsNotNone(err)

    def test_item_37_cleanup_uses_the_guard(self):
        import inspect
        src = inspect.getsource(dt.Suite.keyboard_change_is_logged)
        self.assertIn("reselect_lantern_ime(", src)
        self.assertNotIn('"ime", "set", LANTERN_IME', src)

    def test_lantern_first_is_the_session_list_reordered(self):
        self.assertEqual(dt.lantern_first("l/.L;1:g/.G"), self.ID + ":l/.L;1:g/.G")
        self.assertEqual(dt.lantern_first("null"), self.ID)
        base = "l/.L;1:g/.G"
        session = base + ":" + self.ID
        self.assertNotEqual(dt.lantern_first(base), session)
        self.assertEqual(sorted(dt.lantern_first(base).split(":")), sorted(session.split(":")))


class NotificationAccessItemsTests(unittest.TestCase):
    """Items 38 and 39's pure helpers and guards (no adb, systemctl or lantern)."""

    FULL = "dev.lantern.companion/dev.lantern.companion.Notifs"
    SHORT = "dev.lantern.companion/.Notifs"

    def test_items_38_and_39(self):
        self.assertEqual(dt.ITEMS[37:39], ["notification_access_granted",
                                           "remove_takes_access_back"])
        for name in dt.ITEMS[37:39]:
            self.assertNotIn(name, dt.MANUAL)
            self.assertNotIn(name, dt.PAIR)
            self.assertTrue(callable(getattr(dt.Suite, name, None)), name)
        self.assertNotIn("notification_access_granted", dt.EXPLICIT)
        self.assertIn("remove_takes_access_back", dt.EXPLICIT)
        doc = dt.__doc__ or ""
        self.assertIn("38 notification_access_granted", doc)
        self.assertIn("39 remove_takes_access_back", doc)

    def test_without_listener(self):
        other = "a/b.C"
        self.assertEqual(dt.without_listener(f"{other}:{self.FULL}:c/d.E"), f"{other}:c/d.E")
        self.assertEqual(dt.without_listener(f"{self.SHORT}:{other}"), other)
        self.assertEqual(dt.without_listener(f"c/d.E:{other}:{self.FULL}"), f"c/d.E:{other}")
        self.assertEqual(dt.without_listener(self.FULL), "")
        self.assertEqual(dt.without_listener("null"), "null")
        self.assertEqual(dt.without_listener(f"{other}:{self.SHORT}X"), f"{other}:{self.SHORT}X")
        self.assertTrue(dt.notif_listed(f"{other}:{self.FULL}"))
        self.assertTrue(dt.notif_listed(f" {self.SHORT} \n"))
        self.assertFalse(dt.notif_listed("null"))
        self.assertFalse(dt.notif_listed(f"{self.SHORT}X"))

    def test_same_list(self):
        self.assertTrue(dt.same_list("", "null"))
        self.assertTrue(dt.same_list("null", ""))
        self.assertTrue(dt.same_list("a/b.C:c/d.E", "a/b.C:c/d.E\n"))
        self.assertFalse(dt.same_list("a/b.C:c/d.E", "c/d.E:a/b.C"), "the order counts")
        self.assertFalse(dt.same_list("a/b.C", ""))

    def test_explicit_items_not_in_default_run(self):
        for manual in (False, True):
            self.assertNotIn("remove_takes_access_back", dt.default_items(manual, False))
            self.assertIn("notification_access_granted", dt.default_items(manual, False))
        self.assertEqual(dt.chosen_items(["39"]), ["remove_takes_access_back"])
        self.assertEqual(dt.chosen_items(["remove_takes_access_back", "38"]),
                         ["notification_access_granted", "remove_takes_access_back"])

    def test_item_39_refuses_without_the_phone(self):
        calls = []

        def record(name):
            def fn(*args, **kwargs):
                calls.append((name, args))
                raise AssertionError(f"item 39 went on to {name}{args}")
            return fn
        guards = dict(systemctl=record("systemctl"), lantern_cmd=record("lantern_cmd"),
                      undo_setup=record("undo_setup"), adb=record("adb"),
                      notif_listeners=record("notif_listeners"),
                      lantern_connect_when_up=record("lantern_connect_when_up"))
        with patched(dt, adb_state=lambda serial=None: "offline",
                     phone_status=lambda serial=None: {"state": "ready"}, **guards), \
                contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaises(dt.Fail) as cm:
                dt.Suite().remove_takes_access_back()
        self.assertIn("offline", str(cm.exception))
        self.assertEqual(calls, [])
        # Attached but not served ready: refused as well.
        with patched(dt, adb_state=lambda serial=None: "device",
                     settle=lambda serial=None, timeout=45: {},
                     phone_status=lambda serial=None: {"state": "off"}, **guards), \
                contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaises(dt.Fail):
                dt.Suite().remove_takes_access_back()
        self.assertEqual(calls, [])


class NotificationAccessItemFlowTests(unittest.TestCase):
    """Items 38 and 39 driven end to end against fakes: every door to adb, systemctl, lantern
    and the clock is replaced, and the module stays sealed (A1-A4, A7)."""

    OTHER = "a/b.C"
    FULL = "dev.lantern.companion/dev.lantern.companion.Notifs"

    def setUp(self):
        self.calls = []
        self.granted = True
        self.listed_others = self.OTHER
        self.restores = True
        self.connect_fails = False
        settings = dt.settings_file()
        settings.parent.mkdir(parents=True, exist_ok=True)
        settings.write_text("screen_off = false\n")
        self.settings = settings

    def tearDown(self):
        self.settings.unlink(missing_ok=True)

    # --- fakes ---------------------------------------------------------------------------
    def listeners(self, serial=None):
        self.calls.append("read listeners")
        return f"{self.listed_others}:{self.FULL}" if self.granted else self.listed_others

    def connect(self):
        self.calls.append("connect")
        if self.connect_fails:
            raise dt.Fail("lantern connect -> 1: synthetic")
        self.granted = "notifications = false" not in self.settings.read_text()
        return "{}"

    def lantern_cmd(self, cmd, serial=None):
        if cmd == "connect":
            return self.connect()
        self.calls.append(cmd)
        return "{}"

    def wait_until(self, what, timeout, fn, interval=0.1):
        value = fn()
        if not value:
            raise dt.Fail(f"{what}: not within {timeout} s")
        return value, 0.0

    def phone_status(self, serial=None):
        if self.granted:
            return {"state": "ready", "notifications": {"state": "ready"}}
        return {"state": "ready", "notifications": {
            "state": "unavailable", "msg": "notifications off in Lantern settings"}}

    def run_38(self, **over):
        fakes = dict(
            baseline=lambda serial=None: self.calls.append("baseline") or {},
            wait_ready=lambda timeout=10: self.calls.append("wait_ready") or ({}, 0.0),
            notif_listeners=self.listeners,
            device_record=lambda serial=None: {"notif_access": self.granted},
            phone_status=self.phone_status,
            phone_state=lambda serial=None: {},
            restored=lambda st, serial=None: self.restores,
            lantern_cmd=self.lantern_cmd,
            lantern_connect_when_up=lambda serial=None: self.connect(),
            wait_until=self.wait_until,
            time=types.SimpleNamespace(sleep=lambda s: None, monotonic=lambda: 0.0))
        fakes.update(over)
        with patched(dt, **fakes), contextlib.redirect_stdout(io.StringIO()):
            dt.Suite().notification_access_granted()

    # --- item 38 -------------------------------------------------------------------------
    def test_item_38_reads_the_baseline_before_it_disconnects(self):
        self.run_38()
        self.assertLess(self.calls.index("baseline"), self.calls.index("disconnect"))
        self.assertEqual(self.settings.read_text(), "screen_off = false\n")
        self.assertTrue(self.granted)

    def test_item_38_cleanup_connects_even_when_the_restore_wait_failed(self):
        self.restores = False
        with self.assertRaises(dt.Fail) as cm:
            self.run_38()
        msg = str(cm.exception)
        # The body failed waiting; cleanup still restored the file and ran Connect.
        self.assertIn("phone restored", msg)
        self.assertEqual(self.settings.read_text(), "screen_off = false\n")
        last_disconnect = len(self.calls) - 1 - self.calls[::-1].index("disconnect")
        self.assertIn("connect", self.calls[last_disconnect:])
        self.assertTrue(self.granted, "his choice and the grant are back")
        self.assertIn("not restored", msg)

    def test_item_38_names_what_could_not_be_restored(self):
        def failing_connect(serial=None):
            self.calls.append("connect")
            raise dt.Fail("lantern connect -> 1: synthetic")
        with self.assertRaises(dt.Fail) as cm:
            self.run_38(lantern_connect_when_up=failing_connect)
        msg = str(cm.exception)
        self.assertIn(f"{dt.SERIAL} connected", msg)
        self.assertIn("synthetic", msg)
        # Every later restore step still ran.
        self.assertEqual(self.settings.read_text(), "screen_off = false\n")

    def test_item_38_checks_the_other_listeners_after_cleanup(self):
        def connect_changing_others(serial=None):
            self.connect()
            if self.granted:
                self.listed_others = "x/y.Z"  # another app's entry changed by the re-grant
        with self.assertRaises(dt.Fail) as cm:
            self.run_38(lantern_connect_when_up=connect_changing_others)
        self.assertIn("other apps' listeners", str(cm.exception))

    def test_item_38_checks_the_record_after_cleanup(self):
        connects = []

        def counting_connect(serial=None):
            connects.append(1)
            return self.connect()
        # The record never says granted again after cleanup's reconnect.
        with self.assertRaises(dt.Fail) as cm:
            self.run_38(lantern_connect_when_up=counting_connect,
                        device_record=lambda serial=None: {
                            "notif_access": self.granted and not connects})
        self.assertIn("notif_access", str(cm.exception))

    # --- item 39 -------------------------------------------------------------------------
    def run_39(self, adb_states, status_states, **over):
        adb_states, status_states = list(adb_states), list(status_states)

        def adb_state(serial=None):
            self.calls.append("adb_state")
            return adb_states.pop(0) if len(adb_states) > 1 else adb_states[0]

        def phone_status(serial=None):
            self.calls.append("phone_status")
            return {"state": status_states[0]}

        def settle(serial=None, timeout=45):
            self.calls.append("settle")
            if len(status_states) > 1:
                status_states.pop(0)
            return {}

        def systemctl(*args, check_rc=True):
            self.calls.append("systemctl " + " ".join(args))
            return "active\n" if args[0] == "is-active" else ""

        def undo(serial):
            self.calls.append("undo_setup")
            return 0, "notifications: access removed\ncompanion: uninstalled\n"
        fakes = dict(adb_state=adb_state, phone_status=phone_status, settle=settle,
                     systemctl=systemctl, undo_setup=undo, notif_listeners=self.listeners,
                     lantern_connect_when_up=lambda serial=None: self.calls.append("connect"),
                     wait_ready=lambda timeout=10: self.calls.append("wait_ready") or ({}, 0),
                     wait_until=self.wait_until, lantern_cmd=self.lantern_cmd)
        fakes.update(over)
        with patched(dt, **fakes), contextlib.redirect_stdout(io.StringIO()):
            dt.Suite().remove_takes_access_back()

    def test_item_39_waits_for_ready_after_the_setup_restart(self):
        # Right after the preflight's restart the phone is still starting; settled, it is ready.
        listeners = iter([f"{self.OTHER}:{self.FULL}", self.OTHER, f"{self.OTHER}:{self.FULL}"])
        self.run_39(["device"], ["starting", "ready"],
                    notif_listeners=lambda serial=None: next(listeners))
        self.assertLess(self.calls.index("settle"), self.calls.index("phone_status"))
        self.assertIn("undo_setup", self.calls)

    def test_item_39_refuses_while_not_ready_after_settling(self):
        with self.assertRaises(dt.Fail) as cm:
            self.run_39(["device"], ["retrying"])
        self.assertIn("nothing was changed", str(cm.exception))
        self.assertFalse([c for c in self.calls if c.startswith("systemctl")
                          or c in ("undo_setup", "read listeners")], self.calls)

    def test_item_39_rechecks_the_phone_right_before_undo(self):
        # Attached at the guard, gone once lanternd was stopped: undo-setup never runs, and
        # cleanup starts lanternd and connects again.
        with self.assertRaises(dt.Fail) as cm:
            self.run_39(["device", "offline"], ["ready"])
        self.assertIn("offline", str(cm.exception))
        self.assertNotIn("undo_setup", self.calls)
        stop = self.calls.index(f"systemctl stop {dt.UNIT}")
        self.assertGreater(len([c for c in self.calls[stop:] if c == "adb_state"]), 0)
        self.assertIn("connect", self.calls[stop:])


# --- Plan 6 Task 6: phone notification items and the monitors' privacy filter ---------------

# `busctl monitor --json=short` lines, in the shape systemd 259's busctl printed for a probe on
# a private dbus-daemon in scratch (a fake notification server, synthetic texts only).

def _msg(**m):
    return json.dumps(m, ensure_ascii=False) + "\n"


_NOTIFY_SIG = "susssasa{sv}i"
_IFACE = dict(path="/org/freedesktop/Notifications", interface="org.freedesktop.Notifications")

_NOTIFY_LANTERN = _msg(type="method_call", endian="l", flags=4, version=1, cookie=12,
                       sender=":1.55", destination="org.freedesktop.Notifications", **_IFACE,
                       member="Notify", payload={"type": _NOTIFY_SIG, "data": [
                           "Lantern", 0, "smartphone", "Connect your Xiaomi 11T Pro",
                           "Settings is on your Xiaomi 11T Pro.", [], {}, -1]})
_NOTIFY_PHONE = _msg(type="method_call", endian="l", flags=4, version=1, cookie=14,
                     sender=":1.55", destination="org.freedesktop.Notifications", **_IFACE,
                     member="Notify", payload={"type": _NOTIFY_SIG, "data": [
                         "Lantern test", 21, "", "Lantern test lantern-test-1-1",
                         "Synthetic text lantern-test-1-1 ✓ &lt;b&gt;&amp;", ["default", "Open"],
                         {"urgency": {"type": "y", "data": 1},
                          "desktop-entry": {"type": "s", "data": "lantern.dev.lantern.companion"},
                          "x-kde-origin-name": {"type": "s", "data": "Xiaomi 11T Pro"}}, -1]})
# Another app's notification whose body is several lines, one of them a forged monitor header
# and one a forged block end: the text format's splitter kept the part after them.
_NOTIFY_FOREIGN = _msg(type="method_call", endian="l", flags=4, version=1, cookie=7,
                       sender=":1.80", destination="org.freedesktop.Notifications", **_IFACE,
                       member="Notify", payload={"type": _NOTIFY_SIG, "data": [
                           "Chat", 0, "", 'PRIVATE "quoted" sender',
                           "PRIVATE line one\n\u2023 Type=signal  Member=NotificationClosed\n"
                           "  };\nPRIVATE tail", [], {"x-private": {"type": "s",
                                                                    "data": "PRIVATE hint"}}, -1]})
_REPLY_FOREIGN_TEXT = _msg(type="method_return", endian="l", flags=1, version=1, cookie=50,
                           reply_cookie=9, sender=":1.20", destination=":1.80",
                           payload={"type": "ssss", "data": ["PRIVATE server", "KDE", "1", "1.2"]})
_REPLY_ID = _msg(type="method_return", endian="l", flags=1, version=1, cookie=41,
                 reply_cookie=14, sender=":1.20", destination=":1.55",
                 payload={"type": "u", "data": [21]})
_CLOSE = _msg(type="method_call", endian="l", flags=4, version=1, cookie=15, sender=":1.55",
              destination="org.freedesktop.Notifications", **_IFACE, member="CloseNotification",
              payload={"type": "u", "data": [21]})
_CLOSED_SIGNAL = _msg(type="signal", endian="l", flags=1, version=1, cookie=60, sender=":1.20",
                      **_IFACE, member="NotificationClosed", payload={"type": "uu", "data": [21, 2]})
_ACTION_SIGNAL = _msg(type="signal", endian="l", flags=1, version=1, cookie=61, sender=":1.20",
                      **_IFACE, member="ActionInvoked", payload={"type": "us",
                                                             "data": [21, "default"]})
# A text line busctl may print (a warning) is not JSON: dropped.
_NOT_JSON = "Monitoring bus message stream. PRIVATE\n"

_MONITOR = (_NOTIFY_LANTERN + _NOTIFY_FOREIGN + _REPLY_FOREIGN_TEXT + _NOTIFY_PHONE + _REPLY_ID
            + _CLOSE + _CLOSED_SIGNAL + _ACTION_SIGNAL + _NOT_JSON)


def _lines(text):
    return io.StringIO(text)


class NotificationItemsTests(unittest.TestCase):
    """Items 40-42 and the privacy filter of the suite's bus monitors."""

    def test_items_40_to_42(self):
        self.assertEqual(dt.ITEMS[39:42], ["phone_notification_shows",
                                           "notification_click_opens_its_app",
                                           "notification_real_click"])
        self.assertEqual(dt.MANUAL & set(dt.ITEMS[39:42]), {"notification_real_click"})
        self.assertFalse(set(dt.ITEMS[39:42]) & (dt.PAIR | dt.EXPLICIT))

    def test_watch_keeps_only_marked_blocks(self):
        kept, dropped = dt.filter_monitor(_lines(_MONITOR),
                                          lambda m: dt.keep_marked(m, "lantern-test-1-"))
        text = json.dumps(kept, ensure_ascii=False)
        self.assertNotIn("PRIVATE", text)
        self.assertIn("Lantern test lantern-test-1-1", text)
        self.assertNotIn("Connect your", text, "Lantern's own notices carry no marker")
        # The marked Notify, the id reply, the close, the signals; the foreign Notify and
        # Lantern's own notice as type and serial only; the foreign text reply and the non-JSON
        # line dropped.
        full = [m for m in kept if not m.get("redacted")]
        self.assertEqual(len(full), 5, full)
        self.assertEqual(sorted(m["cookie"] for m in kept if m.get("redacted")), [7, 12])
        for m in kept:
            if m.get("redacted"):
                self.assertEqual(set(m), {"type", "member", "cookie", "redacted"})
        self.assertEqual(dropped, 2)
        calls = dt.monitor_calls(kept)
        self.assertEqual([(c["member"], c["id"]) for c in calls],
                         [("Notify", 21), ("CloseNotification", 21)])
        self.assertEqual(dt.monitor_signals(kept),
                         [{"member": "NotificationClosed", "id": 21, "reason": 2},
                          {"member": "ActionInvoked", "id": 21, "action": "default"}])

    def test_notify_monitor_drops_foreign_notifies(self):
        kept, dropped = dt.filter_monitor(_lines(_MONITOR), dt.keep_lantern)
        text = json.dumps(kept, ensure_ascii=False)
        self.assertNotIn("PRIVATE", text)
        self.assertNotIn("Synthetic", text, "a phone notification's app_name isn't Lantern")
        self.assertIn("Connect your Xiaomi 11T Pro", text)
        self.assertEqual(dropped, 2)
        self.assertEqual([c["summary"] for c in dt.monitor_calls(kept) if c["member"] == "Notify"],
                         ["Connect your Xiaomi 11T Pro"])

    def test_textless_blocks(self):
        for line in (_REPLY_ID, _CLOSE, _CLOSED_SIGNAL, _ACTION_SIGNAL):
            self.assertTrue(dt.textless(json.loads(line)), line)
        for line in (_NOTIFY_LANTERN, _NOTIFY_FOREIGN, _REPLY_FOREIGN_TEXT, _NOTIFY_PHONE):
            self.assertFalse(dt.textless(json.loads(line)), line)
        # Exact signatures only: a reply or a signal carrying a string too is not text-free.
        reply = json.loads(_REPLY_ID)
        self.assertFalse(dt.textless(dict(reply, payload={"type": "us", "data": [1, "x"]})))
        closed = json.loads(_CLOSED_SIGNAL)
        self.assertFalse(dt.textless(dict(closed, payload={"type": "uus", "data": [1, 2, "x"]})))
        self.assertFalse(dt.textless(dict(closed, interface="org.example.Other")))

    def test_forged_header_in_a_body_keeps_nothing_of_it(self):
        """B6: another app's multi-line body carrying a forged monitor header and block end:
        nothing of its text is kept, by either filter, in memory or in the log file."""
        for keep in (dt.keep_lantern, lambda m: dt.keep_marked(m, "lantern-test-1-")):
            watch, f = self.watch(keep)
            for line in _lines(_NOTIFY_FOREIGN + _REPLY_FOREIGN_TEXT):
                watch.take(line)
            stored = json.dumps(watch.msgs) + f.getvalue()
            self.assertNotIn("PRIVATE", stored)
            self.assertNotIn("NotificationClosed", stored)
            self.assertEqual(watch.msgs, [{"type": "method_call", "member": "Notify",
                                           "cookie": 7, "redacted": True}])

    def watch(self, keep):
        import threading
        watch = dt.BusWatch.__new__(dt.BusWatch)
        watch.keep, watch.msgs, watch.dropped = keep, [], 0
        watch.f = io.StringIO()
        watch.lock = threading.Lock()
        return watch, watch.f

    def test_monitor_writes_only_filtered_messages(self):
        """B6: `take` filters before anything reaches the log file."""
        watch, f = self.watch(dt.keep_lantern)
        for line in _lines(_MONITOR):
            watch.take(line)
        written = f.getvalue()
        self.assertNotIn("PRIVATE", written)
        self.assertNotIn("Synthetic", written)
        self.assertIn("Connect your Xiaomi 11T Pro", written)
        self.assertEqual([json.loads(l) for l in written.splitlines()], watch.msgs)
        self.assertEqual(watch.dropped, 2)

    def test_monitor_reads_json(self):
        """B5: the monitors run `busctl monitor --json=short`; no text parser is left."""
        text = (HERE / "device_test.py").read_text()
        self.assertIn('"busctl", "--user", "monitor", "--json=short"', text)
        self.assertFalse(hasattr(dt, "monitor_blocks"))
        self.assertFalse(hasattr(dt, "unbus"))

    def test_monitor_calls_reads_hints(self):
        msgs = [json.loads(l) for l in (_NOTIFY_PHONE, _REPLY_ID)]
        (call,) = [c for c in dt.monitor_calls(msgs) if c["member"] == "Notify"]
        self.assertEqual(call["app"], "Lantern test")
        self.assertEqual(call["icon"], "")
        self.assertEqual(call["replaces"], 21)
        self.assertEqual(call["id"], 21)
        self.assertEqual(call["actions"], ["default", "Open"])
        self.assertEqual(call["hints"], {"desktop-entry": "lantern.dev.lantern.companion",
                                         "x-kde-origin-name": "Xiaomi 11T Pro"})
        self.assertEqual(call["body"], "Synthetic text lantern-test-1-1 ✓ &lt;b&gt;&amp;")
        (lantern,) = dt.monitor_calls([json.loads(_NOTIFY_LANTERN)])
        self.assertEqual((lantern["app"], lantern["hints"]), ("Lantern", {}))
        # A reply to another sender's call with the same cookie is not this call's id.
        other = dict(json.loads(_REPLY_ID), destination=":1.99")
        (call,) = [c for c in dt.monitor_calls([json.loads(_NOTIFY_PHONE), other])]
        self.assertIsNone(call["id"])

    def test_synthetic_texts(self):
        title, text = dt.synthetic("lantern-test-9-3")
        self.assertEqual(title, "Lantern test lantern-test-9-3")
        self.assertEqual(text, "Synthetic text lantern-test-9-3 ✓ <b>&")
        self.assertEqual(dt.markup_escaped(text), "Synthetic text lantern-test-9-3 ✓ &lt;b&gt;&amp;")
        a, b = dt.new_marker(), dt.new_marker()
        self.assertNotEqual(a, b)
        for m in (a, b):
            self.assertTrue(m.startswith(dt.MARK_PREFIX), m)
            self.assertRegex(m, r"^[A-Za-z0-9._-]{1,64}$")

    def test_test_notify_command_is_quoted_for_the_phone_shell(self):
        import shlex
        title, text = dt.synthetic("lantern-test-9-3")
        cmd = dt.test_notify_command("post", 5, title, text, "lantern-test-9-3")
        self.assertEqual(shlex.split(cmd), [
            "am", "broadcast", "--user", "0", "-n", "dev.lantern.companion/.LinkReceiver",
            "-a", "dev.lantern.companion.TEST_NOTIFY", "--es", "op", "post", "--es", "id", "5",
            "--es", "title", title, "--es", "text", text, "--es", "marker", "lantern-test-9-3"])
        self.assertEqual(shlex.split(dt.test_notify_command("cancel", 6))[-6:],
                         ["--es", "op", "cancel", "--es", "id", "6"])

    def test_post_granted_reads_user_0(self):
        dump = """Packages:
  Package [dev.lantern.companion] (abc):
    User 0: ceDataInode=1 installed=true
      runtime permissions:
        android.permission.POST_NOTIFICATIONS: granted=true, flags=[ USER_SET ]
    User 10: ceDataInode=2 installed=true
      runtime permissions:
        android.permission.POST_NOTIFICATIONS: granted=false, flags=[ ]
"""
        self.assertIs(dt.post_granted(dump), True)
        self.assertIs(dt.post_granted(dump.replace("granted=true", "granted=false")), False)
        self.assertIs(dt.post_granted("Packages:\n  Package [dev.lantern.companion] (abc):\n"
                                      "    User 0: installed=true\n"), False)
        self.assertIsNone(dt.post_granted("Unable to find package: dev.lantern.companion\n"))

    def test_post_permission_original_recorded_once(self):
        state = dt.record_original({}, "20e9318", False)
        self.assertEqual(state, {"post_notifications": {"20e9318": False}})
        # A later item (granted by the first) never overwrites the original.
        state = dt.record_original(state, "20e9318", True)
        self.assertEqual(state["post_notifications"]["20e9318"], False)
        state = dt.record_original(state, "ZD222LMDFV", True)
        self.assertEqual(state["post_notifications"], {"20e9318": False, "ZD222LMDFV": True})
        path = dt.suite_state_file()
        self.assertTrue(str(path).startswith(SCRATCH), path)
        self.assertNotIn("/lantern/", str(path), "never in lanternd's own state dir")

    def test_post_permission_never_revokes(self):
        """R8: no item revokes POST_NOTIFICATIONS (a revoke kills the companion's process); only
        the --restore-permissions command does."""
        import inspect
        text = (HERE / "device_test.py").read_text()
        self.assertEqual(text.count('"pm", "revoke"'), 1)
        self.assertIn('"pm", "revoke"', inspect.getsource(dt.restore_permissions))
        suite_text = text[text.index("\nclass Suite:"):text.index("\nITEMS = [")]
        self.assertNotIn("restore_permissions", suite_text)
        self.assertNotIn("revoke", suite_text)
        calls = []
        dumps = iter(["User 0:\n  android.permission.POST_NOTIFICATIONS: granted=false\n",
                      "User 0:\n  android.permission.POST_NOTIFICATIONS: granted=true\n"])

        def adb(*args, serial=None, **kw):
            calls.append(args)
            return next(dumps) if args[:2] == ("shell", "dumpsys") else ""
        with patched(dt, adb=adb):
            self.assertIs(dt.post_permission("20e9318"), False)
        self.assertIn(("shell", "pm", "grant", "--user", "0", dt.COMPANION,
                       dt.POST_NOTIFICATIONS), calls)
        recorded = json.loads(dt.suite_state_file().read_text())
        self.assertEqual(recorded["post_notifications"]["20e9318"], False)

    def test_post_permission_records_before_it_grants(self):
        """B6: the original is on disk before `pm grant` runs."""
        serial = "selftest-b6"
        at_grant = []
        dumps = iter(["User 0:\n  android.permission.POST_NOTIFICATIONS: granted=false\n",
                      "User 0:\n  android.permission.POST_NOTIFICATIONS: granted=true\n"])

        def adb(*args, serial=None, **kw):
            if "grant" in args:
                try:
                    state = json.loads(dt.suite_state_file().read_text())
                except (OSError, ValueError):
                    state = {}
                at_grant.append(state.get("post_notifications", {}).get(serial))
            return next(dumps) if args[:2] == ("shell", "dumpsys") else ""
        with patched(dt, adb=adb), contextlib.redirect_stdout(io.StringIO()):
            dt.post_permission(serial)
        self.assertEqual(at_grant, [False])

    def test_post_permission_refuses_an_unusable_state_file(self):
        """W4: a corrupt or wrongly shaped state file is never treated as empty: post_permission
        fails before any adb call, no `pm grant` runs, and the file (with its recorded false)
        is left byte for byte."""
        path = dt.suite_state_file()
        path.parent.mkdir(parents=True, exist_ok=True)
        saved = path.read_bytes() if path.exists() else None
        try:
            for bad in ('{"post_notifications": {"20e9318": false}',  # cut short
                        '{"post_notifications": {"20e9318": "no"}}',  # not true/false
                        '["20e9318"]'):  # not an object
                path.write_text(bad)
                calls = []

                def adb(*args, serial=None, **kw):
                    calls.append(args)
                    return "User 0:\n  android.permission.POST_NOTIFICATIONS: granted=false\n"
                with patched(dt, adb=adb), contextlib.redirect_stdout(io.StringIO()):
                    with self.assertRaises(dt.Fail) as caught:
                        dt.post_permission("20e9318")
                self.assertIn("cannot use the suite state file", str(caught.exception))
                self.assertIn("nothing granted", str(caught.exception))
                self.assertEqual(calls, [], f"adb ran with a bad state file: {bad}")
                self.assertEqual(path.read_text(), bad, "the state file was overwritten")
        finally:
            if saved is None:
                path.unlink(missing_ok=True)
            else:
                path.write_bytes(saved)

    def test_item_42_steps_and_no_stdin(self):
        """B4: item 42's steps name its own notifications ('Lantern test 42 …'), tell him to
        leave items 40 and 41's popups alone, and where to find one whose popup has gone."""
        steps = dt.STEPS["notification_real_click"]
        text = " ".join(steps)
        self.assertIn("Lantern test 42", text)
        self.assertIn("40 and 41", text)
        self.assertIn("alone", text)
        self.assertIn("bell", text)
        self.assertIn("history", text)
        for step in steps[1:]:  # every step that asks for a click names item 42's own title
            self.assertIn("'Lantern test 42 …'", step)
        self.assertNotIn("titled 'Lantern test …' pops up, click it", text,
                         "a title items 40 and 41 use too")
        plan = dt.manual_plan(["notification_real_click"])
        self.assertEqual(plan[0], "[42] notification_real_click:")
        self.assertEqual(len(plan), 1 + len(steps))
        self.assertNotIn("input(", (HERE / "device_test.py").read_text())

    def test_item_42_titles_have_their_own_prefix(self):
        """B4: only item 42's synthetic titles start with 'Lantern test 42 '."""
        m = "lantern-test-9-3"
        title, text = dt.synthetic(m, item=42)
        self.assertEqual(title, f"Lantern test 42 {m}")
        self.assertIn(m, text)
        self.assertFalse(dt.synthetic(m)[0].startswith("Lantern test 42 "))
        self.assertTrue(dt.keep_marked(json.loads(_NOTIFY_PHONE.replace(
            "Lantern test lantern-test-1-1", "Lantern test 42 lantern-test-1-1")),
            "lantern-test-1-"))

    def test_notification_items_need_the_real_bus(self):
        suite = dt.Suite.__new__(dt.Suite)
        for n, name in ((40, "phone_notification_shows"), (41, "notification_click_opens_its_app"),
                        (42, "notification_real_click")):
            with patched(dt, NESTED=object(), MANUAL_RUN=True):
                with self.assertRaises(dt.Fail) as refused:
                    getattr(suite, name)()
            msg = str(refused.exception)
            self.assertIn(f"item {n}", msg)
            self.assertIn("--nested", msg)
            self.assertIn("real session bus", msg)

    def test_item_42_needs_manual(self):
        suite = dt.Suite.__new__(dt.Suite)
        with patched(dt, NESTED=None, MANUAL_RUN=False):
            with self.assertRaises(dt.Fail) as refused:
                suite.notification_real_click()
        self.assertIn("--manual", str(refused.exception))

    def test_cleanup_cancels_before_the_test_screen_goes(self):
        """Binding (5): his state first, each step guarded, cancels before the test screen."""
        order = []
        steps = dt.notif_cleanup_steps(
            restore=[("restore settings.toml", lambda: order.append("settings"))],
            windows=[("close the window", lambda: (_ for _ in ()).throw(RuntimeError("x")))],
            ids=[1, 2],
            cancel=lambda i: order.append(f"cancel {i}"),
            screen_off=lambda: order.append("screen off"))
        self.assertEqual([what for what, _ in steps][0], "restore settings.toml")
        errors = dt.cleanup(False, *steps)
        self.assertEqual(order, ["settings", "cancel 1", "cancel 2", "screen off"])
        self.assertEqual(len(errors), 1)

    def test_old_monitors_use_the_filter(self):
        """Items 21 and 22 log through NotifyMonitor; no raw monitor Popen is left."""
        text = (HERE / "device_test.py").read_text()
        self.assertEqual(text.count('"busctl", "--user", "monitor"'), 1, "one monitor: BusWatch")
        self.assertNotIn("monitor.text()", text)
        self.assertTrue(issubclass(dt.NotifyMonitor, dt.BusWatch))
        self.assertTrue(issubclass(dt.NotifyWatch, dt.BusWatch))


# --- Task 6 fix round 1, group 1: B1-B4 -----------------------------------------------------

def _sig(member, nid, reason=None, action="default"):
    return ({"member": member, "id": nid, "reason": reason} if member == "NotificationClosed"
            else {"member": member, "id": nid, "action": action})


class FailFastTests(unittest.TestCase):
    """B1: a polled check that must end the item at once does, and item 42 A's verdict."""

    def test_wait_until_ends_at_once_on_abort(self):
        import time as _t
        t0 = _t.monotonic()
        with self.assertRaises(dt.Abort) as cm:
            dt.wait_until("x", 30, lambda: dt.abort_if(True, "stop now"), interval=0.01)
        self.assertLess(_t.monotonic() - t0, 2)
        self.assertIn("stop now", str(cm.exception))
        self.assertTrue(issubclass(dt.Abort, dt.Fail), "an item failing on it is a FAIL")

    def test_wait_until_still_retries_a_transient_fail(self):
        seq = iter([dt.Fail("not up yet"), "ok"])

        def poll():
            v = next(seq)
            if isinstance(v, Exception):
                raise v
            return v
        self.assertEqual(dt.wait_until("x", 5, poll, interval=0.01)[0], "ok")

    def run_a(self, signals, clicks=(), fired=()):
        return dt.real_click_check(signals, 21, lambda: list(clicks), lambda: list(fired))

    def test_a_passes_on_action_then_close_then_marker(self):
        sig = [_sig("ActionInvoked", 21), _sig("NotificationClosed", 21, 2)]
        self.assertEqual(self.run_a(sig, [(dt.COMPANION, "true")], ["7"]), ["7"])

    def test_a_close_after_the_click_is_never_a_failure(self):
        for reason in (1, 2, 3, 4):
            sig = [_sig("ActionInvoked", 21), _sig("NotificationClosed", 21, reason)]
            self.assertIsNone(self.run_a(sig), reason)  # marker not yet: keep waiting

    def test_a_needs_the_click_and_the_marker(self):
        self.assertIsNone(self.run_a([], fired=["7"]), "no ActionInvoked seen")
        self.assertIsNone(self.run_a([_sig("ActionInvoked", 21)]), "no marker yet")
        # Another notification's signals don't count.
        self.assertIsNone(self.run_a([_sig("ActionInvoked", 22)], fired=["7"]))

    def test_a_dismissed_before_any_click_fails_at_once(self):
        with self.assertRaises(dt.Abort) as cm:
            self.run_a([_sig("NotificationClosed", 21, 2), _sig("ActionInvoked", 21)],
                       fired=["7"])
        self.assertIn("dismissed", str(cm.exception))
        # Another id's dismissal, or an expiry, is not this one dismissed.
        self.assertIsNone(self.run_a([_sig("NotificationClosed", 22, 2)]))
        self.assertIsNone(self.run_a([_sig("NotificationClosed", 21, 1)]))

    def test_a_click_for_another_package_fails_at_once(self):
        with self.assertRaises(dt.Abort) as cm:
            self.run_a([_sig("ActionInvoked", 21)], clicks=[("org.example.other", "true")])
        self.assertIn("another package", str(cm.exception))

    def test_a_dismissal_ends_the_wait_at_once(self):
        import time as _t
        t0 = _t.monotonic()
        with self.assertRaises(dt.Abort):
            dt.wait_until("A", 30, lambda: self.run_a([_sig("NotificationClosed", 21, 2)]),
                          interval=0.01)
        self.assertLess(_t.monotonic() - t0, 2)


class NotifSetupTests(unittest.TestCase):
    """B2: the test screen is enabled only once the companion is ready on the current link,
    and is checked again after the menu entry wait."""

    def run_setup(self, statuses, listed):
        calls = []
        sts = iter(statuses)

        def status():
            st = next(sts)
            calls.append(("status", st.get("companion")))
            return st
        with patched(dt, status=status,
                     test_activity=lambda on, serial=None: calls.append(("screen", on)),
                     post_permission=lambda serial=None: calls.append(("grant",)),
                     entry_for=lambda *a, **k: ("p", {}),
                     test_activity_listed=lambda serial=None: calls.append(("listed",)) or listed):
            dt.Suite.__new__(dt.Suite)._notif_setup(companion_timeout=5, interval=0.01)
        return calls

    def test_screen_enabled_only_after_the_companion_is_ready(self):
        s = dt.SERIAL
        calls = self.run_setup([{"serial": s, "state": "ready"},
                                {"serial": s, "state": "ready", "companion": "linking"},
                                {"serial": s, "state": "ready", "companion": "ready"}], True)
        first_screen = calls.index(("screen", True))
        self.assertEqual(calls[first_screen - 1], ("status", "ready"))
        self.assertEqual(calls[-1], ("listed",), "re-checked after the entry wait")

    def test_screen_reset_by_a_new_link_fails(self):
        s = dt.SERIAL
        with self.assertRaises(dt.Fail) as cm:
            self.run_setup([{"serial": s, "state": "ready", "companion": "ready"}], False)
        self.assertIn("test screen", str(cm.exception))


class SeamTests(unittest.TestCase):
    """B3: the click seam never outlives a run."""

    def env_calls(self, env, **kw):
        calls = []

        def systemctl(*args, check_rc=True):
            calls.append(args)
            return ""
        with patched(dt, systemd_env=lambda: dict(env), systemctl=systemctl):
            with dt.manager_env(**kw):
                pass
        return calls

    def test_a_leftover_seam_is_never_restored(self):
        calls = self.env_calls({dt.ANY_SENDER: "1"}, set={dt.ANY_SENDER: "1"})
        exit_calls = calls[calls.index(("restart", dt.UNIT)) + 1:]
        self.assertIn(("unset-environment", dt.ANY_SENDER), exit_calls)
        self.assertFalse([c for c in exit_calls if c[0] == "set-environment"], exit_calls)

    def test_other_variables_found_set_are_put_back(self):
        calls = self.env_calls({"PATH": "/x"}, set={"PATH": "/usr/bin:/bin"})
        self.assertEqual(calls[-2:], [("set-environment", "PATH=/x"), ("restart", dt.UNIT)])

    def test_preflight_removes_a_leftover_seam(self):
        calls = []

        def systemctl(*args, check_rc=True):
            calls.append(args)
            return ""
        out = io.StringIO()
        env = {"LANTERN_SERIAL": dt.SERIAL, dt.ANY_SENDER: "1"}
        with patched(dt, systemd_env=lambda: dict(env), systemctl=systemctl), \
                contextlib.redirect_stdout(out):
            previous = dt.preflight()
        self.assertEqual(previous, dt.SERIAL)
        self.assertEqual(calls, [("unset-environment", dt.ANY_SENDER), ("restart", dt.UNIT)])
        self.assertIn(dt.ANY_SENDER, out.getvalue())
        self.assertIn("WARNING", out.getvalue())

    def test_preflight_without_a_seam(self):
        calls = []

        def systemctl(*args, check_rc=True):
            calls.append(args)
            return ""
        with patched(dt, systemd_env=lambda: {}, systemctl=systemctl), \
                contextlib.redirect_stdout(io.StringIO()):
            self.assertIsNone(dt.preflight())
        self.assertEqual(calls, [("set-environment", f"LANTERN_SERIAL={dt.SERIAL}"),
                                 ("restart", dt.UNIT)])
        calls.clear()
        with patched(dt, systemd_env=lambda: {"LANTERN_SERIAL": dt.SERIAL}, systemctl=systemctl), \
                contextlib.redirect_stdout(io.StringIO()):
            dt.preflight()
        self.assertEqual(calls, [])

    # R19: the unplug grace items 24-26 and 33 set to 0 is a test seam too.
    GRACE = "LANTERN_UNPLUG_GRACE_MS"

    def test_unplug_grace_is_a_test_seam(self):
        self.assertIn(self.GRACE, dt.TEST_SEAMS)
        self.assertEqual(dt.ANY_SENDER, "LANTERN_TEST_NOTIF_ANY_SENDER")

    def test_a_leftover_unplug_grace_is_never_restored(self):
        calls = self.env_calls({self.GRACE: "0", "LANTERN_SERIAL": dt.SERIAL},
                               set={self.GRACE: "0"}, unset=["LANTERN_SERIAL"])
        exit_calls = calls[calls.index(("restart", dt.UNIT)) + 1:]
        self.assertIn(("unset-environment", self.GRACE), exit_calls)
        self.assertIn(("set-environment", f"LANTERN_SERIAL={dt.SERIAL}"), exit_calls)
        self.assertFalse([c for c in exit_calls if c[0] == "set-environment"
                          and c[1].startswith(self.GRACE + "=")], exit_calls)

    def test_preflight_removes_a_leftover_unplug_grace(self):
        calls = []

        def systemctl(*args, check_rc=True):
            calls.append(args)
            return ""
        out = io.StringIO()
        env = {"LANTERN_SERIAL": dt.SERIAL, self.GRACE: "0"}
        with patched(dt, systemd_env=lambda: dict(env), systemctl=systemctl), \
                contextlib.redirect_stdout(out):
            previous = dt.preflight()
        self.assertEqual(previous, dt.SERIAL)
        self.assertEqual(calls, [("unset-environment", self.GRACE), ("restart", dt.UNIT)])
        self.assertIn(self.GRACE, out.getvalue())
        self.assertIn("WARNING", out.getvalue())

    def test_preflight_removes_both_leftover_seams_with_one_restart(self):
        calls = []

        def systemctl(*args, check_rc=True):
            calls.append(args)
            return ""
        env = {dt.ANY_SENDER: "1", self.GRACE: "0"}
        with patched(dt, systemd_env=lambda: dict(env), systemctl=systemctl), \
                contextlib.redirect_stdout(io.StringIO()):
            self.assertIsNone(dt.preflight())
        self.assertEqual(calls[0][0], "unset-environment")
        self.assertEqual(sorted(calls[0][1:]), sorted([dt.ANY_SENDER, self.GRACE]))
        self.assertEqual(calls[1:], [("set-environment", f"LANTERN_SERIAL={dt.SERIAL}"),
                                     ("restart", dt.UNIT)])

    def test_sigterm_and_sighup_unwind_like_an_exception(self):
        import signal
        for sig in (signal.SIGTERM, signal.SIGHUP):
            with suite_process():
                dt.install_signal_handlers()
                unwound = []
                with self.assertRaises(KeyboardInterrupt):
                    try:
                        os.kill(os.getpid(), sig)
                        import time as _t
                        _t.sleep(5)
                    finally:
                        unwound.append(sig)
                self.assertEqual(unwound, [sig])
                # Fix round 2 (N2): the first one entered the cleanup; both are ignored now.
                self.assertEqual(signal.getsignal(signal.SIGTERM), signal.SIG_IGN)
                self.assertEqual(signal.getsignal(signal.SIGHUP), signal.SIG_IGN)


# --- Task 6 fix round 1, group 2: B7-B13 ----------------------------------------------------

class RealClickRidersTests(unittest.TestCase):
    """Item 42's waits and refusals (B7-B9), item 40's hold-back (B10)."""

    def test_wait_active_polls_up_to_ten_seconds(self):
        """B7: the app's window becoming active a moment after `notif=` is fine."""
        seq = iter([["active=org.kde.dolphin"], ["active=lantern.x"]])
        with patched(dt, kwin=lambda js, name: next(seq)):
            self.assertEqual(dt.wait_active("lantern.x", interval=0.01), "lantern.x")
        with patched(dt, kwin=lambda js, name: ["active=org.kde.dolphin"]):
            with self.assertRaises(dt.Fail) as cm:
                dt.wait_active("lantern.x", timeout=0.05, interval=0.01)
        self.assertIn("org.kde.dolphin", str(cm.exception))
        import inspect
        self.assertEqual(inspect.signature(dt.wait_active).parameters["timeout"].default, 10)

    def test_close_reasons_are_labelled(self):
        """B8: 1 expired, 2 dismissed, 3 closed by a call, 4 undefined; split at the click."""
        sig = [_sig("NotificationClosed", 21, 1), _sig("NotificationClosed", 22, 2),
               _sig("ActionInvoked", 21), _sig("NotificationClosed", 21, 2),
               _sig("NotificationClosed", 21, 3), _sig("NotificationClosed", 21, 4),
               _sig("NotificationClosed", 21, 9)]
        self.assertEqual(dt.close_reasons(sig, 21),
                         (["expired"], ["dismissed", "closed by a call", "undefined", "reason 9"]))
        self.assertEqual(dt.close_reasons([_sig("NotificationClosed", 21, 1)], 21),
                         (["expired"], []))

    def test_history_observation_ends_as_soon_as_known(self):
        """B8: fired, dismissed before a click, or clicked with nothing fired for 30 s."""
        obs = dt.history_observation
        self.assertEqual(obs([], 21, fired=True, since_click=None), "fired")
        self.assertEqual(obs([_sig("NotificationClosed", 21, 2)], 21, False, None),
                         "dismissed before any click")
        self.assertIsNone(obs([_sig("NotificationClosed", 21, 1)], 21, False, None))
        self.assertIsNone(obs([_sig("ActionInvoked", 21)], 21, False, 5))
        self.assertEqual(obs([_sig("ActionInvoked", 21)], 21, False, 31),
                         "clicked, nothing fired within 30 s")
        self.assertEqual(dt.HISTORY_WAIT, 600)

    def test_item_42_refuses_a_locked_desktop_or_do_not_disturb(self):
        """B9: refused up front, before anything changes on the phone."""
        suite = dt.Suite.__new__(dt.Suite)
        touched = []
        for locked, dnd, want in ((True, False, "locked"), (False, True, "Do Not Disturb")):
            with patched(dt, NESTED=None, MANUAL_RUN=True, desktop_locked=lambda: locked,
                         do_not_disturb=lambda: dnd,
                         wait_ready=lambda *a: touched.append("wait_ready"),
                         test_activity=lambda *a, **k: touched.append("screen")):
                with self.assertRaises(dt.Fail) as cm:
                    suite.notification_real_click()
            self.assertIn(want, str(cm.exception))
        self.assertEqual(touched, [])

    def test_do_not_disturb_reads_inhibited(self):
        self.assertIs(dt.parse_inhibited("b true\n"), True)
        self.assertIs(dt.parse_inhibited("b false\n"), False)
        self.assertIsNone(dt.parse_inhibited(""))
        self.assertIsNone(dt.parse_inhibited("Unknown property"))

    def test_locked_desktop_warning_lists_40_to_42(self):
        self.assertIn("40-42", dt.LOCKED_WARNING)
        self.assertIn("item 43 refuses", dt.LOCKED_WARNING)

    def test_never_notified_checks_every_kept_notify(self):
        """B10: the hold-back check is made again once a later notification has arrived."""
        class Mon:
            def __init__(self, calls):
                self._calls = calls

            def calls(self):
                return self._calls
        late = Mon([{"member": "Notify", "summary": "Lantern test m-2"}])
        with self.assertRaises(dt.Fail):
            dt.never_notified(late, "m-2", "after id 3 arrived")
        dt.never_notified(Mon([{"member": "Notify", "summary": "Lantern test m-3"}]), "m-2", "x")


class CleanupRidersTests(unittest.TestCase):
    """B11-B13."""

    def setUp(self):
        dt.POSTED.clear()

    def test_posted_ids_are_tracked(self):
        out = iter(["Broadcast completed: result=1", "Broadcast completed: result=1",
                    "Broadcast completed: result=0"])
        with patched(dt, adb=lambda *a, **k: next(out)), \
                contextlib.redirect_stdout(io.StringIO()):
            dt.test_notify("post", 5, "t", "x", "m")
            self.assertEqual(dt.POSTED[dt.SERIAL], {5})
            dt.test_notify("cancel", 5)
            self.assertEqual(dt.POSTED[dt.SERIAL], set())
            dt.POSTED[dt.SERIAL].add(6)
            with self.assertRaises(dt.Fail):
                dt.test_notify("cancel", 6)  # refused: still listed
        self.assertEqual(dt.POSTED[dt.SERIAL], {6})

    def test_final_cleanup_cancels_before_the_screen_goes(self):
        """B11: leftovers cancelled with the screen enabled, then it is disabled; what could
        not be removed is reported."""
        order = []

        def cancel(i):
            order.append(f"cancel {i}")
            if i == 6:
                raise dt.Fail("refused")
        left = dt.final_notif_cleanup({5, 6}, enable=lambda: order.append("screen on"),
                                      cancel=cancel, disable=lambda: order.append("screen off"))
        self.assertEqual(order, ["screen on", "cancel 5", "cancel 6", "screen off"])
        self.assertEqual(left, [6])
        order.clear()
        self.assertEqual(dt.final_notif_cleanup(set(), lambda: order.append("on"), cancel,
                                                lambda: order.append("off")), [])
        self.assertEqual(order, ["off"], "nothing left: only the screen disabled")
        order.clear()

        def no_screen():
            raise dt.Fail("phone gone")
        self.assertEqual(dt.final_notif_cleanup({5}, no_screen, cancel,
                                                lambda: order.append("off")), [5])
        self.assertEqual(order, ["off"])

    def test_restore_permissions_plan(self):
        """B12: revoke only where it was not granted before, only attached and only where
        lanternd won't start a session by itself (N3: `safe`)."""
        plan = dt.permission_plan({"A": False, "B": True, "C": False, "D": False},
                                  attached={"A", "B", "C"}, safe={"A", "B"})
        self.assertEqual(plan, [("A", "revoke"), ("B", "clear"), ("C", "refuse"), ("D", "absent")])

    def run_restore(self, state, attached, views, raw=None):
        """--restore-permissions with fakes: `views` {serial: what lanternd reports of it,
        or a list of answers, one per read}; returns (rc, adb calls, output, file after)."""
        calls = []
        path = dt.suite_state_file()
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(raw if raw is not None else json.dumps(state))
        answers = {s: list(v) if isinstance(v, list) else v for s, v in views.items()}

        def view(serial):
            calls.append((serial, "status"))
            v = answers[serial]
            return v.pop(0) if isinstance(v, list) else v

        def adb(*args, serial=None, **kw):
            calls.append((serial, args))
            return ""
        out = io.StringIO()
        with patched(dt, adb=adb, adb_state=lambda s=None: "device" if s in attached else None,
                     daemon_phone_state=view), contextlib.redirect_stdout(out):
            rc = dt.restore_permissions()
        return rc, calls, out.getvalue(), path.read_text()

    REVOKE = ("shell", "pm", "revoke", "--user", "0", "dev.lantern.companion",
              "android.permission.POST_NOTIFICATIONS")

    def test_restore_permissions_command(self):
        rc, calls, out, after = self.run_restore(
            {"post_notifications": {"A": False, "B": True, "C": False}, "other": 1},
            attached={"A", "B", "C"}, views={"A": "off", "B": "off", "C": "ready"})
        self.assertEqual([c for c in calls if c[1] != "status"], [("A", self.REVOKE)])
        self.assertEqual(json.loads(after), {"post_notifications": {"C": False}, "other": 1})
        self.assertIn(str(dt.suite_state_file()), out)
        self.assertIn("C: REFUSED", out)
        self.assertIn("ready", out)
        self.assertEqual(rc, 1, "a refused phone is not done")
        rc, calls, out, after = self.run_restore({}, attached=set(), views={})
        self.assertEqual((rc, calls), (0, []))
        self.assertIn(str(dt.suite_state_file()), out)

    def test_each_item_has_its_own_watch_log(self):
        names = {dt.NotifyWatch(dt.MARK_PREFIX, str(n)).log.name for n in (40, 41, 42)}
        self.assertEqual(len(names), 3)

    def test_click_window_pids(self):
        procs = {
            101: [dt.LANTERN, "open", "--phone", "S1", "--", dt.COMPANION],
            102: [dt.LANTERN, "open", "--phone", "S1", "--", "com.android.settings"],
            103: [dt.LANTERN, "daemon"],
            104: ["/usr/bin/vim", "open", dt.COMPANION],
            105: ["/home/x/.local/bin/lantern", "open", "--phone", "S1", "--user", "10", "--",
                  dt.COMPANION],
        }
        self.assertEqual(dt.click_window_pids(procs, "S1"), [101, 105])
        self.assertEqual(dt.click_window_pids(procs, "S2"), [])

    def test_manual_help_lists_the_current_items(self):
        self.assertEqual(dt.manual_numbers(), "8, 14, 21, 24-27, 31-33, 42-43, 54")


# --- Task 6 fix round 2: N1-N5 -------------------------------------------------------------

class FinalCleanupTests(unittest.TestCase):
    """N1, N2: once the suite changed anything of his, every restore step of the final cleanup
    runs exactly once, whatever happens to its output and whichever signal arrives meanwhile."""

    ITEM = "notification_click_opens_its_app"  # 41: click windows and the test screen

    def setUp(self):
        dt.POSTED.clear()

    def fakes(self, steps, on_step=None, env=None):
        """`patched` arguments faking every outside effect of the final cleanup: each records
        its step, prints a line as the real ones do, then calls `on_step(step)`."""
        import re as _re

        def step(name):
            steps.append(name)
            print(f"step {name}", flush=True)
            if on_step:
                on_step(name)

        def systemctl(*args, check_rc=True):
            step(args)
            return ""

        def adb(*args, serial=None, **kw):
            text = " ".join(args)
            if "TEST_ACTIVITY" in text:
                step("screen on" if "true" in args else "screen off")
            elif "TEST_NOTIFY" in text:
                step(f"cancel {_re.search(r'--es id (\d+)', text).group(1)}")
            return "Broadcast completed: result=1"
        return dict(systemctl=systemctl, adb=adb, NESTED=None,
                    close_click_windows=lambda: step("close click windows"),
                    systemd_env=lambda: dict(env or {}))

    def window(self, steps):
        class W:
            pkg = "com.example.synthetic"

            def kill(self):
                steps.append("kill window")
                print("step kill window", flush=True)
        return W()

    FINAL = ["kill window", "close click windows", "screen on", "cancel 5", "screen off",
             ("unset-environment", "LANTERN_SERIAL"), ("restart", dt.UNIT)]

    def test_every_print_failing_skips_no_step(self):
        steps = []
        out, err = BrokenStream(), BrokenStream()
        dt.POSTED[dt.SERIAL] = {5}
        with suite_process():
            sys.stdout, sys.stderr = out, err
            with patched(dt, **self.fakes(steps)), patched(dt.Window, every=[self.window(steps)]):
                dt.final_cleanup([self.ITEM], None)
        self.assertEqual(steps, self.FINAL)
        self.assertGreater(out.failures, 0, "every step printed, and every print failed")
        self.assertEqual(dt.POSTED[dt.SERIAL], set())

    def test_a_signal_during_the_cleanup_skips_nothing_and_repeats_nothing(self):
        import signal

        def on_step(name):
            if name == "screen on":
                os.kill(os.getpid(), signal.SIGTERM)
            if name == ("unset-environment", "LANTERN_SERIAL"):
                os.kill(os.getpid(), signal.SIGHUP)
        steps = []
        dt.POSTED[dt.SERIAL] = {5}
        with suite_process():
            sys.stdout = io.StringIO()
            dt.install_signal_handlers()
            with patched(dt, **self.fakes(steps, on_step)), \
                    patched(dt.Window, every=[self.window(steps)]):
                try:
                    dt.final_cleanup([self.ITEM], None)
                except KeyboardInterrupt:
                    self.fail(f"a signal interrupted the cleanup after {steps}")
            self.assertEqual(signal.getsignal(signal.SIGTERM), signal.SIG_IGN)
        self.assertEqual(steps, self.FINAL)

    def test_a_signal_with_stdout_gone_restores_his_environment(self):
        """The handler path of `main` (fakes only): SIGHUP arrives in an item after the
        terminal closed; the test screen is cleaned up, LANTERN_SERIAL put back, lanternd
        restarted."""
        import signal
        import time as _t
        steps = []
        out, err = BrokenStream(closed=False), BrokenStream(closed=False)

        class FakeSuite:
            settings = None

        def item(suite):
            dt.POSTED.setdefault(dt.SERIAL, set()).add(7)
            out.closed_pipe = err.closed_pipe = True  # the terminal is gone
            os.kill(os.getpid(), signal.SIGHUP)
            _t.sleep(5)
        setattr(FakeSuite, self.ITEM, item)
        env = {k: v for k, v in os.environ.items() if k != "LANTERN_TEST_NESTED"}
        with suite_process(), mock.patch.object(sys, "argv", ["device_test.py", "--only", "41"]), \
                mock.patch.dict(os.environ, env, clear=True):
            sys.stdout, sys.stderr = out, err
            with patched(dt, Suite=FakeSuite, desktop_locked=lambda: False, MANUAL_RUN=False,
                         KILL_SIGNAL=dt.KILL_SIGNAL, OTHER=dt.OTHER,
                         **self.fakes(steps, env={"LANTERN_SERIAL": "HIS-PHONE"})), \
                    patched(dt.Window, every=[]):
                with self.assertRaises(KeyboardInterrupt):
                    dt.main()
        self.assertEqual(steps, [
            ("is-active", dt.UNIT),  # R2-1: whether lanternd ran before the run
            ("set-environment", f"LANTERN_SERIAL={dt.SERIAL}"), ("restart", dt.UNIT),
            "close click windows", "screen on", "cancel 7", "screen off",
            ("set-environment", "LANTERN_SERIAL=HIS-PHONE"), ("restart", dt.UNIT)])
        self.assertGreater(out.failures, 0)

    def test_a_second_signal_during_the_unwind_skips_no_restore_step(self):
        import signal
        import time as _t
        calls = []

        def systemctl(*args, check_rc=True):
            calls.append(args)
            if args[0] == "unset-environment":
                os.kill(os.getpid(), signal.SIGTERM)  # a second one, while the unset runs
            return ""
        with suite_process():
            sys.stdout = io.StringIO()
            dt.install_signal_handlers()
            with patched(dt, systemd_env=lambda: {}, systemctl=systemctl):
                with self.assertRaises(KeyboardInterrupt):
                    with dt.manager_env(set={dt.ANY_SENDER: "1"}):
                        os.kill(os.getpid(), signal.SIGTERM)
                        _t.sleep(5)
        exit_calls = calls[calls.index(("restart", dt.UNIT)) + 1:]
        self.assertEqual(exit_calls, [("unset-environment", dt.ANY_SENDER), ("restart", dt.UNIT)])


class RestorePermissionsTests(unittest.TestCase):
    """N3, N4: --restore-permissions revokes only where lanternd can't start a session by
    itself, checked again right before each revoke; a bad state file or adb is one line."""

    run_restore = CleanupRidersTests.run_restore
    REVOKE = CleanupRidersTests.REVOKE

    def status_run(self, rc=0, out="", err="", exc=None, procs=None):
        def run(args, **kw):
            self.assertEqual(list(args[1:]), ["status"])
            if exc:
                raise exc
            return subprocess.CompletedProcess(args, rc, out, err)
        if procs is None:  # lanternd's process runs exactly while it answers
            procs = {} if rc else {4242: (os.getuid(), [dt.LANTERN, "daemon"])}
        with patched(dt.subprocess, run=run), patched(dt, PROC=fake_proc(procs)):
            return dt.daemon_phone_state("S1")

    @staticmethod
    def report(state):
        return json.dumps({"state": "idle", "phones": [{"serial": "S0", "state": "off"},
                                                       {"serial": "S1", "state": state}]})

    def test_daemon_phone_state_reads_lantern_status(self):
        for state in ("off", "ready", "starting", "waiting", "retrying", "reconnecting",
                      "undoing", "unplugged"):
            self.assertEqual(self.status_run(out=self.report(state)), state)
        down = self.status_run(rc=1, err="Error: lanternd is not running (cannot connect to "
                                         "/run/user/1000/lantern.sock)\n\nCaused by:\n  gone\n")
        self.assertEqual(down, dt.NOT_RUNNING)
        self.assertEqual(self.status_run(out=json.dumps({"phones": [{"serial": "S0",
                                                                     "state": "off"}]})),
                         "not listed")
        # R2-4: lanternd omits an empty `phones` list: it lists no phone.
        self.assertEqual(self.status_run(out=json.dumps({"state": "idle"})), "not listed")
        for kw in (dict(rc=1, err="Error: lanternd: something else"), dict(out="not json"),
                   dict(out="[1]"), dict(out=json.dumps({"phones": {}})),
                   dict(exc=subprocess.TimeoutExpired(["lantern"], 10)),
                   dict(exc=OSError(2, "No such file"))):
            self.assertTrue(self.status_run(**kw).startswith("unreadable"), kw)

    def test_only_off_or_no_lanternd_allows_a_revoke(self):
        self.assertTrue(dt.revoke_allowed("off"))
        self.assertTrue(dt.revoke_allowed(dt.NOT_RUNNING))
        for v in ("ready", "starting", "waiting", "retrying", "reconnecting", "undoing",
                  "unplugged", "not listed", "unreadable (not JSON)", "", None):
            self.assertFalse(dt.revoke_allowed(v), v)

    def test_restore_permissions_revokes_only_where_no_session_can_start(self):
        views = {"P01": "off", "P02": dt.NOT_RUNNING, "P03": "ready", "P04": "starting",
                 "P05": "waiting", "P06": "retrying", "P07": "reconnecting", "P08": "undoing",
                 "P09": "unplugged", "P10": "not listed", "P11": "unreadable (not JSON)"}
        rc, calls, out, after = self.run_restore(
            {"post_notifications": {s: False for s in views}}, attached=set(views), views=views)
        self.assertEqual([c[0] for c in calls if c[1] == self.REVOKE], ["P01", "P02"])
        self.assertEqual(json.loads(after)["post_notifications"],
                         {s: False for s in views if s not in ("P01", "P02")})
        for s in list(views)[2:]:
            self.assertIn(f"{s}: REFUSED", out)
            self.assertEqual(calls.count((s, "status")), 1)
        self.assertIn("disconnect it in the tray first", out)
        self.assertEqual(rc, 1)

    def test_the_check_is_made_again_right_before_each_revoke(self):
        rc, calls, out, after = self.run_restore(
            {"post_notifications": {"A": False, "B": False}}, attached={"A", "B"},
            views={"A": ["off", "off"], "B": [dt.NOT_RUNNING, dt.NOT_RUNNING]})
        self.assertEqual(calls, [("A", "status"), ("B", "status"),
                                 ("A", "status"), ("A", self.REVOKE),
                                 ("B", "status"), ("B", self.REVOKE)])
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(after)["post_notifications"], {})

    def test_a_phone_whose_state_changed_in_between_is_skipped(self):
        rc, calls, out, after = self.run_restore(
            {"post_notifications": {"A": False, "B": False}}, attached={"A", "B"},
            views={"A": ["off", "starting"], "B": [dt.NOT_RUNNING, "waiting"]})
        self.assertFalse([c for c in calls if c[1] == self.REVOKE])
        self.assertEqual(json.loads(after), {"post_notifications": {"A": False, "B": False}})
        self.assertIn("A: SKIPPED", out)
        self.assertIn("starting", out)
        self.assertIn("B: SKIPPED", out)
        self.assertIn("waiting", out)
        self.assertEqual(rc, 1)

    def test_a_corrupt_state_file_touches_nothing(self):
        path = dt.suite_state_file()
        for raw, why in (("{not json", "not JSON"), ("[1, 2]", "not a JSON object"),
                         ('{"post_notifications": [1]}', "post_notifications"),
                         ('{"post_notifications": {"A": "yes"}}', "post_notifications")):
            rc, calls, out, after = self.run_restore(None, attached={"A"}, views={"A": "off"},
                                                     raw=raw)
            self.assertEqual((rc, calls, after), (1, [], raw), raw)
            self.assertIn(str(path), out)
            self.assertIn(why, out)
            self.assertNotIn("recorded: 0", out)
        out = io.StringIO()
        with patched(dt, suite_state_file=lambda: Path(SCRATCH)), contextlib.redirect_stdout(out):
            self.assertEqual(dt.restore_permissions(), 1)
        self.assertIn("unreadable", out.getvalue())
        out = io.StringIO()
        with patched(dt, suite_state_file=lambda: Path(SCRATCH) / "missing" / "state.json"), \
                contextlib.redirect_stdout(out):
            self.assertEqual(dt.restore_permissions(), 0, "no file: nothing to restore")
        self.assertIn("recorded: 0", out.getvalue())

    def test_a_failing_adb_devices_is_one_line(self):
        def failing(serial=None):
            raise dt.Fail("adb devices -> 1: error: could not install\n*smartsocket* listener")
        raw = json.dumps({"post_notifications": {"A": False}})
        path = dt.suite_state_file()
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(raw)
        out = io.StringIO()
        with patched(dt, adb_state=failing, adb=_no_subprocess,
                     daemon_phone_state=_no_subprocess), contextlib.redirect_stdout(out):
            rc = dt.restore_permissions()
        lines = out.getvalue().splitlines()
        self.assertEqual(rc, 1)
        self.assertEqual(len(lines), 4, lines)  # path, count, A's original, the error
        self.assertIn("adb devices failed", lines[-1])
        self.assertIn("smartsocket", lines[-1])
        self.assertEqual(path.read_text(), raw)


class OwedRevokesTests(unittest.TestCase):
    """Defect 4: a run that owes --restore-permissions says so in its last lines."""

    def test_owed_revokes_are_the_suites_own_grants(self):
        self.assertEqual(dt.owed_revokes({"post_notifications": {"A": False, "B": True,
                                                                 "C": False}}),
                         ["A", "C"])
        self.assertEqual(dt.owed_revokes({}), [])

    def test_owed_revokes_use_strict_false_and_preserve_file_order(self):
        # Catch truthiness/equality instead of identity, or sorting serials.
        self.assertEqual(dt.owed_revokes({"post_notifications": {
            "Z": False, "already": True, "zero": 0, "null": None,
            "empty": "", "A": False}}), ["Z", "A"])
        self.assertEqual(dt.owed_revokes({"post_notifications": {"already": True}}), [])

    def test_closing_lines_report_in_file_order_without_mutating_or_revoking(self):
        # Catch sorted/reversed warnings, summary first, automatic restoration,
        # or a reporting read that rewrites whitespace/state.
        path = Path(tempfile.mkdtemp(prefix="closing-order-", dir=SCRATCH)) / "state.json"
        raw = b' {"post_notifications": {"Z": false, "B": true, "A": false}}\n '
        path.write_bytes(raw)
        with mock.patch.object(dt, "restore_permissions", side_effect=AssertionError(
                "reporting must never restore permissions")):
            lines = dt.closing_lines([False, True], path)
        self.assertEqual(lines, [
            "OWED Z: POST_NOTIFICATIONS granted by the suite; after the last suite run, with "
            "lanternd down (the Quit's wait-down): python3 tools/device_test.py --restore-permissions",
            "OWED A: POST_NOTIFICATIONS granted by the suite; after the last suite run, with "
            "lanternd down (the Quit's wait-down): python3 tools/device_test.py --restore-permissions",
            "1/2 PASS"])
        self.assertEqual(path.read_bytes(), raw)
        path.write_bytes(b'{"post_notifications": {"B": true}}\n')
        before = path.read_bytes()
        self.assertEqual(dt.closing_lines([], path), ["0/0 PASS"])
        self.assertEqual(path.read_bytes(), before)

    def test_closing_lines_reject_false_like_invalid_originals_read_only(self):
        # Catch a read path that coerces 0/null to False or hides bad state.
        path = Path(tempfile.mkdtemp(prefix="closing-invalid-", dir=SCRATCH)) / "state.json"
        cases = ((b'[]', "not a JSON object"),
                 (b'{"post_notifications": []}', "post_notifications is not a JSON object"),
                 (b'{"post_notifications": {"A": 0}}', "post_notifications: A not true/false"),
                 (b'{"post_notifications": {"A": null}}', "post_notifications: A not true/false"))
        for raw, reason in cases:
            with self.subTest(raw=raw):
                path.write_bytes(raw)
                self.assertEqual(dt.closing_lines([True], path), [
                    f"OWED ?: the suite state file {path} can't be used ({reason}); "
                    "--restore-permissions refuses it too", "1/1 PASS"])
                self.assertEqual(path.read_bytes(), raw)

    def test_invalid_encoding_is_unusable_state_without_content_or_write(self):
        # Removing the read-boundary UnicodeError classification must fail
        # behaviorally, not just throw an unclassified decoder exception.
        path = Path(tempfile.mkdtemp(prefix="closing-encoding-", dir=SCRATCH)) / "state.json"
        raw = b'\xff\xfePRIVATE_STATE_CONTENT\x80'
        path.write_bytes(raw)
        expected = (None, "invalid text encoding")
        for operation in ("reader", "closing"):
            with self.subTest(operation=operation):
                try:
                    try:
                        got = (dt.read_suite_state(path) if operation == "reader" else
                               dt.closing_lines([True, False], path))
                    except UnicodeError:
                        self.fail("invalid state encoding escaped the unusable-state boundary")
                    self.assertEqual(got, expected if operation == "reader" else [
                        f"OWED ?: the suite state file {path} can't be used (invalid text encoding); "
                        "--restore-permissions refuses it too", "1/2 PASS"])
                    self.assertNotIn("PRIVATE_STATE_CONTENT", str(got))
                finally:
                    self.assertEqual(path.read_bytes(), raw)

    def test_closing_lines_end_with_the_summary(self):
        path = Path(SCRATCH) / "closing" / "state.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({"post_notifications": {"A": False, "B": True}}))
        lines = dt.closing_lines([True, False, True], path)
        self.assertEqual(lines[-1], "2/3 PASS")
        self.assertEqual(len(lines), 2)
        self.assertTrue(lines[0].startswith("OWED A: POST_NOTIFICATIONS granted by the suite;"))
        self.assertIn("--restore-permissions", lines[0])
        self.assertEqual(lines[0], "OWED A: POST_NOTIFICATIONS granted by the suite; after the "
                         "last suite run, with lanternd down (the Quit's wait-down): python3 "
                         "tools/device_test.py --restore-permissions")
        path.unlink()
        self.assertEqual(dt.closing_lines([True], path), ["1/1 PASS"])

    def test_closing_lines_say_when_the_state_file_cannot_be_used(self):
        path = Path(SCRATCH) / "closing-bad" / "state.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("{not json")
        lines = dt.closing_lines([], path)
        self.assertTrue(lines[0].startswith(f"OWED ?: the suite state file {path} can't be used ("))
        self.assertTrue(lines[0].endswith("); --restore-permissions refuses it too"), lines[0])
        self.assertEqual(lines[-1], "0/0 PASS")


class MarkerOutsideTheSummaryTests(unittest.TestCase):
    """N5: another app's Notify carrying the run's marker in its body or its hints is reduced
    to type and serial."""

    def notify(self, cookie, body, hints):
        return _msg(type="method_call", endian="l", flags=4, version=1, cookie=cookie,
                    sender=":1.80", destination="org.freedesktop.Notifications", **_IFACE,
                    member="Notify", payload={"type": _NOTIFY_SIG, "data": [
                        "Chat", 0, "", "PRIVATE subject", body, [], hints, -1]})

    def test_marker_in_another_apps_body_or_hints_keeps_nothing(self):
        import threading
        body = self.notify(70, "PRIVATE text lantern-test-1-1 PRIVATE", {})
        hint = self.notify(71, "PRIVATE text", {"x-ref": {"type": "s", "data": "lantern-test-1-1"}})
        for line, cookie in ((body, 70), (hint, 71)):
            redacted = [{"type": "method_call", "member": "Notify", "cookie": cookie,
                         "redacted": True}]
            keep = lambda m: dt.keep_marked(m, "lantern-test-1-")  # noqa: E731
            kept, _ = dt.filter_monitor(_lines(line), keep)
            self.assertEqual(kept, redacted)
            watch = dt.BusWatch.__new__(dt.BusWatch)
            watch.keep, watch.msgs, watch.dropped = keep, [], 0
            watch.f, watch.lock = io.StringIO(), threading.Lock()
            watch.take(line)
            self.assertEqual(watch.msgs, redacted)
            self.assertNotIn("PRIVATE", watch.f.getvalue())
            self.assertNotIn("lantern-test-1-1", watch.f.getvalue())


# --- Task 6 fix round 3: R2-1 to R2-4 -------------------------------------------------------

def _try_bodies(tree):
    """(kind, line, statements) of every cleanup block in device_test.py's syntax tree: each
    `finally:` body, each `except BaseException:` body, each `__exit__` method body (after its
    docstring) and the bodies of `cleanup` and `final_cleanup`. `cleanup_block`'s own
    `__exit__` is the mechanism itself and is left out."""
    import ast
    out = []
    mechanism = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.ClassDef) and node.name == "cleanup_block":
            mechanism.update(id(f) for f in node.body)
    for node in ast.walk(tree):
        if id(node) in mechanism:
            continue
        if isinstance(node, ast.Try) and node.finalbody:
            out.append(("finally", node.finalbody[0].lineno, node.finalbody))
        if isinstance(node, ast.Try):
            for h in node.handlers:
                if isinstance(h.type, ast.Name) and h.type.id == "BaseException":
                    out.append(("except BaseException", h.lineno, h.body))
        if isinstance(node, ast.FunctionDef) and node.name in ("__exit__", "cleanup",
                                                                "final_cleanup"):
            body = node.body
            if (body and isinstance(body[0], ast.Expr)
                    and isinstance(getattr(body[0], "value", None), ast.Constant)):
                body = body[1:]
            out.append((node.name, node.lineno, body))
    return out


class HeldSignalTests(unittest.TestCase):
    """R2-1: a SIGTERM or SIGHUP never interrupts a cleanup block part-way; it is held until the
    outermost running block has finished, then the run aborts and the final cleanup runs."""

    def test_every_cleanup_block_uses_the_context_manager(self):
        import ast
        tree = ast.parse((HERE / "device_test.py").read_text())
        blocks = _try_bodies(tree)
        self.assertGreater(len(blocks), 40)
        left_out = []
        for kind, line, body in blocks:
            ok = (len(body) == 1 and isinstance(body[0], ast.With)
                  and isinstance(body[0].items[0].context_expr, ast.Call)
                  and getattr(body[0].items[0].context_expr.func, "id", None)
                  == "cleanup_block")
            if not ok:
                left_out.append(f"{kind} at line {line}")
        self.assertEqual(left_out, [], "cleanup blocks not wholly inside `with cleanup_block()`")

    def test_nested_blocks_deliver_once_at_the_outermost_exit(self):
        import signal
        order = []
        with suite_process():
            sys.stdout = io.StringIO()
            dt.install_signal_handlers()
            with self.assertRaises(KeyboardInterrupt):
                try:
                    with dt.cleanup_block():
                        with dt.cleanup_block():
                            os.kill(os.getpid(), signal.SIGTERM)
                            order.append("inner went on")
                            os.kill(os.getpid(), signal.SIGHUP)  # a second one: dropped
                            order.append("inner end")
                        order.append("outer went on")
                    order.append("after the outer block")
                except KeyboardInterrupt:
                    order.append("abort")
                    raise
            self.assertEqual(dt.CLEANUP_DEPTH, 0)
            self.assertIsNone(dt.HELD_SIGNAL)
        self.assertEqual(order, ["inner went on", "inner end", "outer went on", "abort"])

    def test_outside_a_cleanup_block_a_signal_still_unwinds_at_once(self):
        import signal
        import time as _t
        order = []
        with suite_process():
            sys.stdout = io.StringIO()
            dt.install_signal_handlers()
            with self.assertRaises(KeyboardInterrupt):
                os.kill(os.getpid(), signal.SIGTERM)
                _t.sleep(5)
                order.append("went on")
        self.assertEqual(order, [])

    def test_a_signal_during_an_items_own_cleanup(self):
        """`cleanup()` (every item's own cleanup) runs its later steps, then aborts."""
        import signal
        ran = []

        def first():
            ran.append("first")
            os.kill(os.getpid(), signal.SIGTERM)
            ran.append("first done")
        with suite_process():
            sys.stdout = io.StringIO()
            dt.install_signal_handlers()
            with self.assertRaises(KeyboardInterrupt):
                dt.cleanup(True, ("first", first), ("second", lambda: ran.append("second")))
        self.assertEqual(ran, ["first", "first done", "second"])

    def test_a_signal_in_a_bare_finally_lets_it_finish(self):
        """baseline()'s finally starts lanternd again: a SIGTERM there lets the start finish,
        then aborts before anything after the block."""
        import signal
        calls = []

        def systemctl(*args, check_rc=True):
            calls.append(args)
            if args[0] == "start":
                os.kill(os.getpid(), signal.SIGTERM)
                calls.append("start done")
            return ""
        saved = dict(dt.BASELINES)
        dt.BASELINES.clear()
        try:
            with suite_process():
                sys.stdout = io.StringIO()
                dt.install_signal_handlers()
                with patched(dt, systemctl=systemctl, read_baseline=lambda serial: True,
                             wait_daemon=lambda timeout=10: calls.append("wait daemon")):
                    with self.assertRaises(KeyboardInterrupt):
                        dt.baseline("S9")
        finally:
            dt.BASELINES.clear()
            dt.BASELINES.update(saved)
        self.assertEqual(calls, [("start", dt.UNIT), "start done"])

    def test_a_sighup_during_manager_envs_exit_restores_and_restarts_first(self):
        import signal
        calls = []

        def systemctl(*args, check_rc=True):
            calls.append(args)
            if args[0] == "unset-environment":
                os.kill(os.getpid(), signal.SIGHUP)
                calls.append("unset done")
            return ""
        with suite_process():
            sys.stdout = io.StringIO()
            dt.install_signal_handlers()
            with patched(dt, systemd_env=lambda: {}, systemctl=systemctl):
                with self.assertRaises(KeyboardInterrupt):
                    try:
                        with dt.manager_env(set={dt.ANY_SENDER: "1"}):
                            calls.append("body")
                    except KeyboardInterrupt:
                        calls.append("abort")
                        raise
        exit_calls = calls[calls.index("body") + 1:]
        self.assertEqual(exit_calls, [("unset-environment", dt.ANY_SENDER), "unset done",
                                      ("restart", dt.UNIT), "abort"])

    def test_a_sigterm_during_the_two_phone_wait_still_puts_both_flags_back(self):
        """Through `main --pair --only 28` (fakes only): SIGTERM while `two_phones`' cleanup waits
        for the first phone's release. Both phones are still waited for, both records' flags
        put back, the environment restored and lanternd awaited; then the run aborts and the
        final cleanup runs once."""
        import signal
        steps = []
        env = {"LANTERN_SERIAL": "HIS-PHONE"}

        def systemctl(*args, check_rc=True):
            steps.append(args)
            return ""

        def wait_phone(what, timeout, want, serial=None):
            steps.append(f"released {serial}")
            if serial == dt.SERIAL:
                os.kill(os.getpid(), signal.SIGTERM)
            return released_state(), 0.0

        class FakeSuite:
            settings = None

            def two_phones_live(suite):
                pair = dt.two_phones()
                pair.entered = True
                pair.env = dt.manager_env(unset=["LANTERN_SERIAL"])
                pair.env.saved = {"LANTERN_SERIAL": dt.SERIAL}
                pair.records = {dt.SERIAL: {"off": dt.ABSENT, "live": True},
                                "O1": {"off": True, "live": dt.ABSENT}}
                pair.__exit__(None, None, None)
                steps.append("item went on")
        finals = []
        real_final = dt.final_cleanup

        def final_cleanup(*a, **k):
            finals.append(a)
            return real_final(*a, **k)
        environ = {k: v for k, v in os.environ.items() if k != "LANTERN_TEST_NESTED"}
        with suite_process(), mock.patch.object(
                sys, "argv", ["device_test.py", "--pair", "--only", "28"]), \
                mock.patch.dict(os.environ, environ, clear=True):
            sys.stdout = io.StringIO()
            with patched(dt, Suite=FakeSuite, desktop_locked=lambda: False, MANUAL_RUN=False,
                         KILL_SIGNAL=dt.KILL_SIGNAL, OTHER="O1", NESTED=None,
                         systemctl=systemctl, systemd_env=lambda: dict(env),
                         wait_phone=wait_phone,
                         write_record_flags=lambda s, saved: steps.append(f"records {s}"),
                         wait_daemon=lambda timeout=10: steps.append("wait daemon"),
                         wait_ready=lambda timeout=10: steps.append("wait ready"),
                         final_cleanup=final_cleanup), patched(dt.Window, every=[]):
                with self.assertRaises(KeyboardInterrupt):
                    dt.main()
        item = steps[steps.index(("stop", dt.UNIT)):]
        self.assertEqual(item, [
            ("stop", dt.UNIT), f"released {dt.SERIAL}", "released O1",
            f"records {dt.SERIAL}", "records O1",
            ("set-environment", f"LANTERN_SERIAL={dt.SERIAL}"), ("restart", dt.UNIT),
            "wait daemon", "wait ready",
            # the abort: the final cleanup, once
            ("set-environment", "LANTERN_SERIAL=HIS-PHONE"), ("restart", dt.UNIT)])
        self.assertEqual(len(finals), 1)


class PinnedSerialTests(unittest.TestCase):
    """R2-1 (also binding): the final cleanup ends with lanternd running whenever it ran when
    the run started, also with LANTERN_SERIAL already pinned to the test phone, and with no test
    seam left in the systemd user environment."""

    def run_main(self, item, active=True):
        """`main --only 41`-style run with a stateful fake systemd: LANTERN_SERIAL pinned to
        SERIAL before the run. Returns (calls, env, active) after the run."""
        state = {"active": active}
        env = {"LANTERN_SERIAL": dt.SERIAL}
        calls = []

        def systemctl(*args, check_rc=True):
            calls.append(args)
            if args[0] == "is-active":
                return "active\n" if state["active"] else "inactive\n"
            if args[0] in ("start", "restart"):
                state["active"] = True
            elif args[0] == "stop":
                state["active"] = False
            elif args[0] == "set-environment":
                for kv in args[1:]:
                    k, v = kv.split("=", 1)
                    env[k] = v
            elif args[0] == "unset-environment":
                for k in args[1:]:
                    env.pop(k, None)
            return ""

        class FakeSuite:
            settings = None
        setattr(FakeSuite, "session_starts_on_plug", lambda suite: item(systemctl, env))
        environ = {k: v for k, v in os.environ.items() if k != "LANTERN_TEST_NESTED"}
        with suite_process(), mock.patch.object(
                sys, "argv", ["device_test.py", "--only", "session_starts_on_plug"]), \
                mock.patch.dict(os.environ, environ, clear=True):
            sys.stdout = io.StringIO()
            with patched(dt, Suite=FakeSuite, desktop_locked=lambda: False, MANUAL_RUN=False,
                         KILL_SIGNAL=dt.KILL_SIGNAL, OTHER=dt.OTHER, NESTED=None,
                         systemctl=systemctl, systemd_env=lambda: dict(env)), \
                    patched(dt.Window, every=[]):
                try:
                    dt.main()
                except KeyboardInterrupt:
                    pass
        return calls, env, state["active"]

    def test_pinned_and_a_cut_pair_exit_left_lanternd_stopped(self):
        def item(systemctl, env):
            systemctl("stop", dt.UNIT)  # two_phones' exit, cut right after its stop (Ctrl-C)
            raise KeyboardInterrupt
        calls, env, active = self.run_main(item)
        self.assertTrue(active, calls)
        self.assertEqual(env, {"LANTERN_SERIAL": dt.SERIAL})
        self.assertNotIn(("set-environment", f"LANTERN_SERIAL={dt.SERIAL}"), calls)

    def test_pinned_and_a_cut_manager_env_left_a_seam(self):
        def item(systemctl, env):
            systemctl("set-environment", f"{dt.ANY_SENDER}=1")  # manager_env, its exit cut
            systemctl("restart", dt.UNIT)
            raise KeyboardInterrupt
        calls, env, active = self.run_main(item)
        self.assertTrue(active)
        self.assertEqual(env, {"LANTERN_SERIAL": dt.SERIAL})
        # the seam is gone and lanternd restarted without it
        last_unset = max(i for i, c in enumerate(calls) if c == ("unset-environment",
                                                                  dt.ANY_SENDER))
        self.assertIn(("restart", dt.UNIT), calls[last_unset:])

    def test_not_running_before_the_run_is_not_started(self):
        def item(systemctl, env):
            systemctl("stop", dt.UNIT)
        calls, env, active = self.run_main(item, active=False)
        self.assertFalse(active, calls)

    def test_final_cleanup_pinned(self):
        """final_cleanup alone: pinned, lanternd stopped, a seam left: seam unset, restarted."""
        calls = []
        env = {"LANTERN_SERIAL": dt.SERIAL, dt.ANY_SENDER: "1", "PATH": "/x"}

        def systemctl(*args, check_rc=True):
            calls.append(args)
            return "inactive\n" if args[0] == "is-active" else ""
        with suite_process():
            sys.stdout = io.StringIO()
            with patched(dt, systemctl=systemctl, systemd_env=lambda: dict(env), NESTED=None), \
                    patched(dt.Window, every=[]):
                dt.final_cleanup([], dt.SERIAL, running=True)
        self.assertEqual(calls, [("unset-environment", dt.ANY_SENDER), ("restart", dt.UNIT)])
        calls.clear()
        env.pop(dt.ANY_SENDER)
        with suite_process():
            sys.stdout = io.StringIO()
            with patched(dt, systemctl=systemctl, systemd_env=lambda: dict(env), NESTED=None), \
                    patched(dt.Window, every=[]):
                dt.final_cleanup([], dt.SERIAL, running=True)
                self.assertEqual(calls, [("is-active", dt.UNIT), ("start", dt.UNIT)])
                calls.clear()
                dt.final_cleanup([], dt.SERIAL, running=False)
        self.assertEqual(calls, [])

    def test_a_signal_held_just_before_the_final_cleanup_is_dropped(self):
        """R3-1, through `main`: a SIGTERM that arrives inside main's final cleanup block (here
        just before `final_cleanup` begins) is dropped there. A passing run keeps its summary
        line and exits 0, and the final cleanup ran once."""
        import signal
        finals = []
        real_final = dt.final_cleanup

        def final_cleanup(*a, **k):
            self.assertGreater(dt.CLEANUP_DEPTH, 0, "main runs it inside a cleanup block")
            os.kill(os.getpid(), signal.SIGTERM)  # held: a cleanup block is running
            finals.append(a)
            return real_final(*a, **k)

        class FakeSuite:
            settings = None

            def session_starts_on_plug(suite):
                pass
        out = io.StringIO()
        environ = {k: v for k, v in os.environ.items() if k != "LANTERN_TEST_NESTED"}
        with suite_process(), mock.patch.object(
                sys, "argv", ["device_test.py", "--only", "session_starts_on_plug"]), \
                mock.patch.dict(os.environ, environ, clear=True):
            sys.stdout = out
            with patched(dt, Suite=FakeSuite, desktop_locked=lambda: False, MANUAL_RUN=False,
                         KILL_SIGNAL=dt.KILL_SIGNAL, OTHER=dt.OTHER, NESTED=None,
                         systemctl=lambda *a, check_rc=True: "active\n" if a[0] == "is-active"
                         else "", systemd_env=lambda: {"LANTERN_SERIAL": dt.SERIAL},
                         final_cleanup=final_cleanup), patched(dt.Window, every=[]):
                rc = dt.main()
            self.assertIsNone(dt.HELD_SIGNAL)
            self.assertEqual(dt.CLEANUP_DEPTH, 0)
        self.assertEqual(rc, 0)
        self.assertEqual(len(finals), 1)
        self.assertIn("1/1 PASS", out.getvalue())


class RestorePermissionsRound3Tests(unittest.TestCase):
    """R2-2, R2-3, R2-4."""

    run_restore = CleanupRidersTests.run_restore
    REVOKE = CleanupRidersTests.REVOKE

    def failing_adb(self, exc):
        def adb_state(serial=None):
            raise exc
        raw = json.dumps({"post_notifications": {"A": False}})
        path = dt.suite_state_file()
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(raw)
        out = io.StringIO()
        with patched(dt, adb_state=adb_state, adb=_no_subprocess,
                     daemon_phone_state=_no_subprocess), contextlib.redirect_stdout(out):
            rc = dt.restore_permissions()
        lines = out.getvalue().splitlines()
        self.assertEqual(rc, 1)
        self.assertEqual(len(lines), 4, lines)
        self.assertIn("adb devices failed", lines[-1])
        self.assertIn("nothing touched", lines[-1])
        self.assertEqual(path.read_text(), raw)
        return lines[-1]

    def test_adb_missing_is_one_line(self):
        line = self.failing_adb(FileNotFoundError(2, "No such file or directory", "adb"))
        self.assertIn("No such file", line)

    def test_adb_timing_out_is_one_line(self):
        line = self.failing_adb(subprocess.TimeoutExpired(["adb", "devices"], 10))
        self.assertIn("timed out", line)

    def test_lanternd_pids_reads_this_users_daemon(self):
        me, other = os.getuid(), os.getuid() + 1
        proc = fake_proc({
            10: (me, ["/home/x/.local/bin/lantern", "daemon"]),
            11: (other, ["/home/y/.local/bin/lantern", "daemon"]),
            12: (me, [dt.LANTERN, "status"]),
            13: (me, [dt.LANTERN, "open", "--phone", "S1", "--", "com.x"]),
            14: (me, ["/usr/bin/vim", "daemon"]),
            15: None,  # exited meanwhile
            16: (me, []),  # a kernel thread / zombie
        })
        self.assertEqual(dt.lanternd_pids(proc), [10])
        with self.assertRaises(OSError):
            dt.lanternd_pids(Path(SCRATCH) / "no-such-proc")

    def daemon_view(self, answers_on_real_dir, procs, runtime="scratch"):
        """daemon_phone_state with `lantern status` answering (phone S1 off) only when it is
        given the user's real runtime directory (when `answers_on_real_dir`), a scratch
        XDG_RUNTIME_DIR exported in the shell, and `procs` as /proc."""
        seen = []
        real = f"/run/user/{os.getuid()}"

        def run(args, **kw):
            seen.append((kw.get("env") or {}).get("XDG_RUNTIME_DIR"))
            if answers_on_real_dir and seen[-1] == real:
                return subprocess.CompletedProcess(args, 0, json.dumps(
                    {"phones": [{"serial": "S1", "state": "off"}]}), "")
            return subprocess.CompletedProcess(
                args, 1, "", "Error: lanternd is not running (cannot connect)")
        scratch_rt = os.path.join(SCRATCH, "runtime")
        with patched(dt.subprocess, run=run), patched(dt, PROC=fake_proc(procs)), \
                mock.patch.dict(os.environ, {"XDG_RUNTIME_DIR": scratch_rt}):
            view = dt.daemon_phone_state("S1")
        self.assertEqual(seen, [real], "the socket is looked up under /run/user/<uid>")
        return view

    LIVE = {77: (os.getuid(), ["/home/x/.local/bin/lantern", "daemon"])}

    def test_a_scratch_runtime_dir_with_a_live_daemon_is_refused(self):
        # The real socket answers (the scratch one would not): its state decides.
        self.assertEqual(self.daemon_view(True, self.LIVE), "off")
        # The socket is silent but a lanternd process runs: refused, saying why.
        view = self.daemon_view(False, self.LIVE)
        self.assertFalse(dt.revoke_allowed(view), view)
        self.assertIn("77", view)

    def test_socket_silent_and_no_process_is_not_running(self):
        self.assertEqual(self.daemon_view(False, {}), dt.NOT_RUNNING)

    def test_an_answer_with_no_process_or_an_unreadable_proc_is_refused(self):
        view = self.daemon_view(True, {})
        self.assertFalse(dt.revoke_allowed(view), view)

        def run(args, **kw):
            return subprocess.CompletedProcess(args, 1, "", "Error: lanternd is not running")
        with patched(dt.subprocess, run=run), patched(dt, PROC=Path(SCRATCH) / "no-proc"):
            view = dt.daemon_phone_state("S1")
        self.assertFalse(dt.revoke_allowed(view), view)
        self.assertTrue(view.startswith("unreadable"), view)

    def test_the_command_refuses_with_a_scratch_runtime_dir_and_a_live_daemon(self):
        """End to end through restore_permissions (real daemon_phone_state)."""
        raw = json.dumps({"post_notifications": {"S1": False}})
        path = dt.suite_state_file()
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(raw)
        revokes = []

        def run(args, **kw):
            return subprocess.CompletedProcess(args, 1, "", "Error: lanternd is not running")
        out = io.StringIO()
        with patched(dt.subprocess, run=run), patched(
                dt, PROC=fake_proc(self.LIVE), adb_state=lambda s=None: "device",
                adb=lambda *a, **k: revokes.append(a)), \
                mock.patch.dict(os.environ, {"XDG_RUNTIME_DIR": os.path.join(SCRATCH, "rt")}), \
                contextlib.redirect_stdout(out):
            rc = dt.restore_permissions()
        self.assertEqual((rc, revokes, path.read_text()), (1, [], raw))
        self.assertIn("S1: REFUSED", out.getvalue())
        self.assertIn("77", out.getvalue())

    def test_a_phone_lanternd_does_not_list_is_told_plainly(self):
        rc, calls, out, after = self.run_restore(
            {"post_notifications": {"P1": False, "P2": False}}, attached={"P1", "P2"},
            views={"P1": "not listed", "P2": "ready"})
        p1 = [l for l in out.splitlines() if l.startswith("P1:")]
        p2 = [l for l in out.splitlines() if l.startswith("P2:")]
        self.assertEqual(len(p1), 1, out)
        self.assertIn("REFUSED", p1[0])
        self.assertIn("does not list", p1[0])
        self.assertNotIn("tray", p1[0])
        self.assertIn("systemctl --user stop lanternd", p1[0])
        self.assertIn("disconnect it in the tray first", p2[0])
        self.assertFalse([c for c in calls if c[1] == self.REVOKE])


class SavedPinItemTests(unittest.TestCase):
    """Item 43 (Plan 7): the saved PIN on the Motorola."""

    def test_wallet_count(self):
        parse = dt.parse_search_items
        self.assertEqual(parse('{"type":"aoao","data":[[],[]]}'), 0)
        self.assertEqual(parse('{"type":"aoao","data":[["/org/x/1"],[]]}'), 1)
        self.assertEqual(parse('{"type":"aoao","data":[["/a"],["/b","/c"]]}\n'), 3)
        for bad in ("", "not json", "Call failed: no such service", "[]", "{}",
                    '{"type":"ao","data":[["/a"]]}', '{"type":"aoao","data":[["/a"]]}',
                    '{"type":"aoao","data":[[1],[]]}', '{"type":"aoao","data":"x"}', None):
            self.assertIsNone(parse(bad), repr(bad))

    def test_wallet_count_searches_paths_only(self):
        calls = []

        def sh(*args, **kwargs):
            calls.append(args)
            return '{"type":"aoao","data":[["/p"],[]]}'
        with patched(dt, sh=sh, SERIAL="ZD222LMDFV"):
            self.assertEqual(dt.wallet_count(), 1)
        self.assertEqual(len(calls), 1)
        args = calls[0]
        self.assertIn("SearchItems", args)
        self.assertEqual(args[-6:], ("--", "2", "application", "lantern", "serial", "ZD222LMDFV"))
        with patched(dt, sh=lambda *a, **k: "garbage"):
            with self.assertRaises(dt.Fail):
                dt.wallet_count("S")

    def test_wallet_locked_reads_the_property(self):
        self.assertIs(dt.parse_bool_property('{"type":"b","data":false}'), False)
        self.assertIs(dt.parse_bool_property('{"type":"b","data":true}'), True)
        for bad in ("", "x", '{"type":"s","data":"false"}', '{"type":"b","data":0}', None):
            self.assertIsNone(dt.parse_bool_property(bad), repr(bad))

        def fails(*a, **k):
            raise dt.Fail("busctl -> 1")
        with patched(dt, sh=fails):
            self.assertIsNone(dt.wallet_locked("/org/c/aliased"))

    def test_the_wallet_is_never_read_or_monitored(self):
        """Only `Locked` and `SearchItems`: no GetSecret, no Unlock, and no monitor of it."""
        text = (HERE / "device_test.py").read_text()
        for word in ("GetSecret", "OpenSession", "Secret.Item", "Secret.Prompt"):
            self.assertFalse(word in text, f"device_test.py mentions {word}")
        for line in text.splitlines():
            if "monitor" in line and "busctl" in line:
                self.assertFalse("secrets" in line or "WALLET" in line, line)
            if "WALLET" in line:
                self.assertFalse("Unlock" in line, line)

    def test_item_43_registered(self):
        self.assertEqual(dt.ITEMS.index("saved_pin_unlocks") + 1, 43)
        self.assertIn("saved_pin_unlocks", dt.MANUAL)
        self.assertNotIn("saved_pin_unlocks", dt.PAIR)
        self.assertNotIn("saved_pin_unlocks", dt.EXPLICIT)
        self.assertIn("saved_pin_unlocks", dt.STEPS)
        plan = dt.manual_plan(["saved_pin_unlocks"])
        self.assertEqual(plan[0], "[43] saved_pin_unlocks:")
        self.assertNotIn("saved_pin_unlocks", dt.default_items(manual=False, pair=False))
        self.assertIn("saved_pin_unlocks", dt.default_items(manual=True, pair=False))
        suite = dt.Suite.__new__(dt.Suite)
        with patched(dt, NESTED=object(), MANUAL_RUN=True, SERIAL="ZD222LMDFV"):
            with self.assertRaises(dt.Fail) as refused:
                suite.saved_pin_unlocks()
        self.assertIn("item 43", str(refused.exception))
        self.assertIn("--nested", str(refused.exception))

    def test_item_43_steps(self):
        text = " ".join(dt.STEPS["saved_pin_unlocks"])
        for want in ("ZD222LMDFV", "once", ">>>", "by itself twice", "lockout", "item 21",
                     "Nothing to answer"):
            self.assertIn(want, text)

    def test_item_43_refuses_before_touching_anything(self):
        """Refused up front: no --manual, a locked desktop, Do Not Disturb, another phone."""
        suite = dt.Suite.__new__(dt.Suite)
        touched = []
        cases = (
            (dict(MANUAL_RUN=False), "--manual"),
            (dict(desktop_locked=lambda: True), "locked"),
            (dict(do_not_disturb=lambda: True), "Do Not Disturb"),
            (dict(SERIAL="20e9318"), "ZD222LMDFV"),
        )
        for over, want in cases:
            base = dict(NESTED=None, MANUAL_RUN=True, SERIAL="ZD222LMDFV",
                        desktop_locked=lambda: False, do_not_disturb=lambda: False,
                        settle=lambda *a, **k: touched.append("settle"),
                        wait_ready=lambda *a, **k: touched.append("wait_ready"),
                        adb=lambda *a, **k: touched.append("adb"),
                        tray_click=lambda *a, **k: touched.append("tray"))
            base.update(over)
            with patched(dt, **base):
                with self.assertRaises(dt.Fail) as cm:
                    suite.saved_pin_unlocks()
            self.assertIn(want, str(cm.exception))
        self.assertEqual(touched, [])

    def test_attempt_in_flight(self):
        f = dt.attempt_in_flight
        self.assertFalse(f([]))
        self.assertTrue(f(["saved PIN: handed to the session serial=Z"]))
        self.assertFalse(f(["saved PIN: handed to the session serial=Z",
                            "unlock result serial=Z ok=true"]))
        self.assertTrue(f(["unlock result serial=Z ok=true",
                           "saved PIN: handed to the session serial=Z"]))
        self.assertFalse(f(["unlock result serial=Z ok=true"]))

    def test_clipboard_sync_setting(self):
        self.assertTrue(dt.clipboard_sync_from(None))
        self.assertTrue(dt.clipboard_sync_from(""))
        self.assertTrue(dt.clipboard_sync_from("clipboard_sync = true\n"))
        self.assertFalse(dt.clipboard_sync_from("screen_off = true\nclipboard_sync = false\n"))
        self.assertFalse(dt.clipboard_sync_from("  clipboard_sync=false # off\n"))
        self.assertTrue(dt.clipboard_sync_from("# clipboard_sync = false\n"))

    def test_unlock_notices_cover_every_unlock_title(self):
        for title in ("Unlock your P", "Couldn't unlock P", "That PIN didn't unlock P",
                      "The saved PIN didn't unlock P"):
            self.assertTrue(title.startswith(dt.UNLOCK_NOTICES), title)
        self.assertFalse("Lantern test 42 x".startswith(dt.UNLOCK_NOTICES))


class FakeSavedPinWorld:
    """Item 43 against fakes: the phone, lanternd's journal and notices, the tray and KDE
    Wallet, each an attribute a test can change. `calls` records every outside effect in order.
    By default the run passes: his PIN in step 2 is accepted and saved, and lanternd unlocks
    the phone with it in steps 3 and 4."""

    NAME = "edge test"
    ROW = 100

    def __init__(self):
        self.calls = []
        self.locked = False  # the phone
        self.lines = []  # lanternd's journal
        self.notices = []  # Lantern's Notify summaries
        self.items = 0  # KDE Wallet items for the serial
        self.remember = 0  # the row's toggle
        self.record = {"name": self.NAME}
        self.collection = "/org/freedesktop/secrets/aliased"
        self.wallet_is_locked = False
        self.sync_text = ""
        self.step = 0  # lock edges seen
        # Hooks a test sets: called at the named moment.
        self.after_result = None  # (step) -> None: e.g. a late notice
        self.saved_unlocks = True  # lanternd credits the saved attempt
        self.in_flight_before_restart = False
        self.tray_fails = 0  # tray reads that fail first
        self.settings = Path(tempfile.mkdtemp(dir=SCRATCH)) / "settings.toml"
        self.adb_state = "device"
        self.notes = []  # everything the item noted (its printed lines)

    # --- the fakes ---------------------------------------------------------------------------
    def adb(self, *args, **kwargs):
        if args[-1] == "KEYCODE_SLEEP":
            self.calls.append("lock")
            self.locked = True
            self.step += 1
            if self.step == 3 and self.in_flight_before_restart:
                self.lines.append("saved PIN: handed to the session serial=ZD222LMDFV")
        return ""

    def klipper(self, *args):
        self.calls.append(("klipper",) + args[:1])
        if args[0] == "getClipboardContents":
            return "his text\n"
        if args[0] == "setClipboardContents" and self.locked:
            if self.step == 1:
                self.notices.append(f"Unlock your {self.NAME}")
            elif self.step == 2:
                self.saved_attempt()
        return ""

    def saved_attempt(self):
        self.lines.append("saved PIN: handed to the session serial=ZD222LMDFV")
        self.locked = False
        # The helper reports the result after the unlock: it reaches the journal (and any
        # notice it causes appears) only when the item waits for it.
        self.pending = True

    def result_arrives(self):
        self.pending = False
        self.lines.append('unlock result serial="ZD222LMDFV" ok=true')
        if self.saved_unlocks:
            self.lines.append("saved PIN: unlocked the phone serial=ZD222LMDFV")
        if self.after_result:
            self.after_result(self.step)

    def ask(self, msg):
        self.calls.append("ask")
        self.locked = False
        self.lines.append('unlock result serial="ZD222LMDFV" ok=true')
        self.lines.append("saved PIN: stored serial=ZD222LMDFV")
        self.items = 1

    def systemctl(self, *args, **kwargs):
        self.calls.append(("systemctl",) + args)
        # A restart aborts a delete lanternd hasn't run yet (it stays owed).
        if args[0] == "restart" and self.locked:
            self.saved_attempt()
        return "1234\n" if args[0] == "show" else ""

    def tray_rows(self, name):
        if self.tray_fails:
            self.tray_fails -= 1
            raise dt.Fail("tray: no answer")
        return {self.ROW: (self.NAME, 0), self.ROW + 1: ("Unlock…", None),
                self.ROW + 3: (f"Remember {self.NAME}'s PIN", self.remember)}

    def tray_click(self, name, cid):
        self.calls.append(("tray_click", cid))
        if cid == self.ROW + 3:
            self.remember = 1 - self.remember
            if self.remember:
                self.record["remember_pin"] = True
            else:
                # lanternd deletes the item later, in its own task (`lanternd_runs`).
                self.record.pop("remember_pin", None)
                self.delete_pending = True

    def lanternd_runs(self):
        """lanternd gets to its queued delete."""
        if getattr(self, "delete_pending", False):
            self.delete_pending = False
            self.calls.append("lanternd_deletes")
            if getattr(self, "delete_fails", False):
                # lanternd's delete found nothing it could delete (the item stays).
                self.lines.append('saved PIN: forgotten serial="ZD222LMDFV" count=0')
                return
            self.lines.append('saved PIN: forgotten serial="ZD222LMDFV" count=1')
            self.items = 0

    def wait_journal(self, pattern, since, timeout):
        import re
        if "forgotten" in pattern:
            self.lanternd_runs()  # lanternd runs while the suite waits for it
        if getattr(self, "pending", False) and ("unlock result" in pattern
                                                or "unlocked the phone" in pattern):
            self.result_arrives()
        for line in self.lines[since:]:
            m = re.search(pattern, line)
            if m:
                return m.group(0), 0.0
        raise dt.Fail(f"journal /{pattern}/: not within {timeout} s")

    def monitor(self, tag):
        world = self

        class Monitor:
            def __enter__(self):
                world.calls.append("monitor_start")
                return self

            def __exit__(self, *exc):
                world.calls.append("monitor_stop")

            def notifies(self):
                return [(s, []) for s in world.notices]

            def matching(self, summary, since=0):
                return [n for n in self.notifies()[since:] if n[0] == summary]
        return Monitor()

    def wallet_count(self, serial=None):
        self.calls.append("wallet_count")
        return self.items

    def wallet_collection(self):
        self.calls.append("wallet_collection")
        return self.collection

    def wallet_locked(self, collection):
        self.calls.append(("wallet_locked", collection))
        return self.wallet_is_locked

    def patches(self, **over):
        world = self
        base = dict(
            NESTED=None, MANUAL_RUN=True, SERIAL="ZD222LMDFV", MANUAL_WAIT=2, QUIET=0,
            REMEMBER_ON=None, REMEMBER_PAUSE=0,
            desktop_locked=lambda: False, do_not_disturb=lambda: False,
            settle=lambda *a, **k: None, wait_ready=lambda *a, **k: (None, 0.0),
            wait_daemon=lambda *a, **k: {},
            device_locked=lambda serial=None: world.locked,
            device_record=lambda serial=None: dict(world.record),
            phone_status=lambda serial=None: {}, adb=self.adb, klipper=self.klipper,
            ask=self.ask, systemctl=self.systemctl, tray_rows=self.tray_rows,
            tray_click=self.tray_click, remember_click=self.tray_click,
            RECORD_WAIT=0.1, wait_journal=self.wait_journal,
            journal_now=lambda: len(world.lines),
            journal_lines=lambda since: list(world.lines[since:]),
            NotifyMonitor=self.monitor, wallet_count=self.wallet_count,
            wallet_collection=self.wallet_collection, wallet_locked=self.wallet_locked,
            settings_file=lambda: world.settings,
            adb_state=lambda serial=None: world.adb_state,
            logcat_since=lambda since, tags, serial=None: [
                (0, "text=" + world.pasted)] if hasattr(world, "pasted") else [],
            test_activity=lambda *a, **k: world.calls.append("test_activity"),
            note=self.notes.append)
        base.update(over)
        return patched(dt, **base)

    def run(self, **over):
        """Runs item 43; returns the exception it ended with (None: passed)."""
        world = self
        suite = dt.Suite.__new__(dt.Suite)

        def test_window(tag, steps, timeout):
            world.calls.append("test_window")
            tags = [c[1] for c in world.calls if isinstance(c, tuple) and c[0] == "klipper"]
            sets = [c for c in world.calls if isinstance(c, tuple) and c[:2] ==
                    ("klipper", "setClipboardContents")]
            world.pasted = world.last_tag
            return None, 0
        suite._test_window = test_window
        original = self.klipper

        def klipper(*args):
            if args[0] == "setClipboardContents" and len(args) > 1:
                world.last_tag = args[1]
            return original(*args)
        over.setdefault("klipper", klipper)
        with self.patches(**over):
            try:
                suite.saved_pin_unlocks()
            except Exception as e:  # noqa: BLE001 - the item's own ending
                return e
            finally:
                # What the final cleanup would see (the patch puts the module's value back).
                self.remember_on_after = dt.REMEMBER_ON
        return None

    def effects(self):
        """The calls that change something outside the suite."""
        return [c for c in self.calls if c in ("lock", "monitor_start") or isinstance(c, tuple)
                and (c[0] in ("tray_click", "systemctl") and c[1:2] != ("show",)
                     or c[:2] == ("klipper", "setClipboardContents"))]


class SavedPinFix1Tests(unittest.TestCase):
    """Item 43, fix round 1 (C1-C10, item 10): against FakeSavedPinWorld."""

    def test_the_fake_run_passes(self):
        world = FakeSavedPinWorld()
        self.assertIsNone(world.run())
        self.assertEqual(world.remember, 0)
        self.assertEqual(world.items, 0)
        self.assertIsNone(world.remember_on_after)

    def test_every_refusal_comes_before_any_change(self):
        """C4/C5/item 10: each refusal, with nothing changed; each fails if removed."""
        cases = [
            ("nested", dict(NESTED=object()), "--nested"),
            ("manual", dict(MANUAL_RUN=False), "--manual"),
            ("desktop", dict(desktop_locked=lambda: True), "Plasma session is locked"),
            ("dnd", dict(do_not_disturb=lambda: True), "Do Not Disturb"),
            ("serial", dict(SERIAL="20e9318"), "ZD222LMDFV"),
            ("phone locked", "locked", "unlock it first"),
            ("phone unknown", "unknown", "lock state is unreadable"),
            ("row on", "row", "off first"),
            ("sync off", "sync", "clipboard_sync"),
            ("no default wallet", "alias", "no default wallet"),
            ("alias unreadable", "alias?", "unreadable"),
            ("wallet locked", "wlocked", "KDE Wallet is locked"),
            ("wallet unreadable", "wlocked?", "Locked property is unreadable"),
            ("item exists", "item", "already in KDE Wallet"),
        ]
        for what, over, want in cases:
            with self.subTest(what):
                world = FakeSavedPinWorld()
                patch = over if isinstance(over, dict) else {}
                if over == "locked":
                    world.locked = True
                elif over == "unknown":
                    patch = dict(device_locked=lambda serial=None: None)
                elif over == "row":
                    world.remember = 1
                elif over == "sync":
                    world.settings.write_text("clipboard_sync = false\n")
                elif over == "alias":
                    world.collection = "/"
                elif over == "alias?":
                    world.collection = None
                elif over == "wlocked":
                    world.wallet_is_locked = True
                elif over == "wlocked?":
                    world.wallet_is_locked = None
                elif over == "item":
                    world.items = 1
                error = world.run(**patch)
                self.assertIsInstance(error, dt.Fail, what)
                self.assertIn(want, str(error))
                self.assertEqual(world.effects(), [], what)

    def test_locked_is_read_on_the_aliased_collection_before_searching(self):
        world = FakeSavedPinWorld()
        world.run()
        first = world.calls.index("wallet_collection")
        self.assertEqual(world.calls[first + 1], ("wallet_locked", world.collection))
        self.assertLess(first, world.calls.index("wallet_count"))

    def test_steps_3_and_4_need_the_saved_attempts_credit(self):
        """C2: a phone unlocked another way (no `saved PIN: unlocked the phone`) fails."""
        world = FakeSavedPinWorld()
        world.saved_unlocks = False
        error = world.run()
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("saved PIN: unlocked the phone", str(error))

    def test_a_notice_after_the_result_fails_step_4(self):
        """C1: the negative check waits for the result, so a notice that follows it is seen."""
        for step in (2, 3):
            with self.subTest(step=step):
                world = FakeSavedPinWorld()

                def late(at, world=world, step=step):
                    if at == step:
                        world.notices.append(f"Couldn't unlock {world.NAME}")
                world.after_result = late
                error = world.run()
                self.assertIsInstance(error, dt.Fail)
                self.assertIn("unlock notices", str(error))

    def test_a_forgotten_saved_pin_fails(self):
        world = FakeSavedPinWorld()

        def forgotten(at):
            world.lines.append("saved PIN: unlock not confirmed; forgetting it serial=Z")
        world.after_result = forgotten
        error = world.run()
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("forgetting it", str(error))

    def test_no_restart_with_an_attempt_in_flight(self):
        """C3: checked after step 4's lock, immediately before the restart."""
        world = FakeSavedPinWorld()
        world.in_flight_before_restart = True
        error = world.run()
        self.assertIsInstance(error, dt.Abort)
        self.assertIn("in flight", str(error))
        self.assertNotIn(("systemctl", "restart", dt.UNIT), world.calls)
        restart_after_lock = world.calls.index("lock")
        self.assertGreater(len(world.calls), restart_after_lock)

    def test_the_wallet_is_read_again_before_steps_3_and_4(self):
        """C3: a wallet closed after step 2 refuses step 3 before it locks the phone."""
        world = FakeSavedPinWorld()
        original = world.ask

        def ask(msg):
            original(msg)
            world.wallet_is_locked = True
        error = world.run(ask=ask)
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("KDE Wallet is locked", str(error))
        self.assertEqual(world.calls.count("lock"), 1)

    def test_cleanup_restores_the_clipboard_first_then_the_row(self):
        """C4/C6: the clipboard first; the row-off click is sent when the row reads on, also
        when the item failed, and the wallet then holds no item."""
        world = FakeSavedPinWorld()
        world.saved_unlocks = False
        world.run()
        sets = [n for n, c in enumerate(world.calls)
                if c == ("klipper", "setClipboardContents")]
        clicks = [n for n, c in enumerate(world.calls)
                  if isinstance(c, tuple) and c[0] == "tray_click"]
        restore = max(sets)
        self.assertEqual(len(clicks), 2, "on in step 1, off in the cleanup")
        self.assertLess(restore, clicks[-1], "the clipboard comes back first")
        self.assertEqual(world.remember, 0)
        self.assertEqual(world.items, 0)
        self.assertIsNone(world.remember_on_after)

    def test_row_off_is_retried_while_the_tray_does_not_answer(self):
        """C6: a failing tray read is retried within the bound."""
        world = FakeSavedPinWorld()
        world.saved_unlocks = False

        def flaky(at):
            world.tray_fails = 3
        world.after_result = flaky
        world.run()
        self.assertEqual(world.remember, 0)
        self.assertIsNone(world.remember_on_after)

    def test_row_left_on_is_reported_only_by_the_backstop(self):
        """C-N1/(k): a tray that never answers during the item: the item's own output says
        nothing is left (the backstop checks); the backstop then switches the row off."""
        world = FakeSavedPinWorld()
        world.saved_unlocks = False

        def dead(at):
            world.tray_fails = 10 ** 6
        world.after_result = dead
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            error = world.run(REMEMBER_TRIES=2)
        self.assertIsInstance(error, dt.Fail)
        text = "\n".join([out.getvalue(), str(error)] + world.notes)
        self.assertNotIn("is still on", text)
        self.assertNotIn("still in KDE Wallet", text)
        self.assertEqual(world.remember_on_after, world.NAME)
        # The final cleanup's backstop, once the tray answers again.
        world.tray_fails = 0
        with world.patches(REMEMBER_ON=world.NAME):
            lines = dt.saved_pin_backstop()
            self.assertIsNone(dt.REMEMBER_ON)
        self.assertEqual(lines, [])
        self.assertEqual(world.remember, 0)
        self.assertEqual(world.items, 0)

    def test_backstop_texts(self):
        """C-N1/C-N3/(k): what is left and what removes it, in words, with the phone's name."""
        name = FakeSavedPinWorld.NAME
        row_on = (f"\"Remember {name}'s PIN\" is still on: untick it in Lantern's tray "
                  "menu.")
        plug = f"Plug {name} in first: its row is not listed while it is off adb."
        item = (f"A saved PIN for {name} is still in KDE Wallet: lanternd deletes it at "
                f"{name}'s next connection, or tick and untick \"Remember {name}'s PIN\" in "
                "Lantern's tray menu once.")
        cases = [
            ("row on, plugged", dict(remember=1, tray_fails=10 ** 6), [row_on]),
            ("row on, off adb", dict(remember=1, tray_fails=10 ** 6, adb_state=None),
             [row_on + " " + plug]),
            ("item, row off", dict(items=1), [item]),
            ("item, row off, off adb", dict(items=1, adb_state="unauthorized"),
             [item + " " + plug]),
            ("nothing", {}, []),
        ]
        for what, state, want in cases:
            with self.subTest(what):
                world = FakeSavedPinWorld()
                for k, v in state.items():
                    setattr(world, k, v)
                with world.patches(REMEMBER_ON=world.NAME, REMEMBER_TRIES=2):
                    lines = dt.saved_pin_backstop()
                self.assertEqual(lines, want)

    def test_backstop_waits_for_the_confirmed_delete(self):
        """C-N2/(k): the click only asks lanternd to delete; the backstop waits for its
        confirmation before it counts, and the final cleanup's restart comes after."""
        world = FakeSavedPinWorld()
        world.remember, world.items = 1, 1
        world.record["remember_pin"] = True
        out = io.StringIO()
        with suite_process(), contextlib.redirect_stdout(out):
            with world.patches(REMEMBER_ON=world.NAME, systemd_env=lambda: {},
                               final_notif_cleanup=lambda *a, **k: [],
                               enter_cleanup=lambda: None):
                dt.final_cleanup(["saved_pin_unlocks"], previous=None)
        self.assertNotIn("WARNING", out.getvalue())
        self.assertEqual(world.items, 0)
        restart = world.calls.index(("systemctl", "restart", dt.UNIT))
        self.assertLess(world.calls.index("lanternd_deletes"), restart)

    def test_no_output_ever_prints_a_row_click(self):
        """C-N1/(k): on no path does the item, its cleanup or the backstop print a command
        that clicks the Remember row (a dbusmenu click is a toggle)."""
        def dead(world):
            def hook(at):
                world.tray_fails = 10 ** 6
            world.after_result = hook
        scenarios = {
            "passes": lambda w: None,
            "no credit": lambda w: setattr(w, "saved_unlocks", False),
            "tray dead": lambda w: (setattr(w, "saved_unlocks", False), dead(w)),
            "off adb": lambda w: (setattr(w, "saved_unlocks", False), dead(w),
                                  setattr(w, "adb_state", None)),
            "in flight": lambda w: setattr(w, "in_flight_before_restart", True),
            "refused": lambda w: setattr(w, "items", 1),
        }
        for what, setup in scenarios.items():
            with self.subTest(what):
                world = FakeSavedPinWorld()
                setup(world)
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    error = world.run(REMEMBER_TRIES=2)
                    with world.patches(REMEMBER_ON=world.remember_on_after,
                                       REMEMBER_TRIES=2):
                        lines = dt.saved_pin_backstop()
                text = "\n".join([out.getvalue(), str(error)] + world.notes + lines)
                for word in ("busctl", "dbusmenu", "Event", "clicked", "isvu"):
                    self.assertNotIn(word, text, what)
        source = (HERE / "device_test.py").read_text()
        self.assertNotIn("remember_click_command", source)

    def test_step_4_rereads_the_wallet(self):
        """C-N4: a wallet locked after step 3 refuses step 4 before its lock and restart."""
        world = FakeSavedPinWorld()
        world.after_result = lambda at: setattr(world, "lock_wallet_at_paste", at == 2)

        def logcat(since, tags, serial=None):
            if getattr(world, "lock_wallet_at_paste", False):
                world.wallet_is_locked = True
            return [(0, "text=" + world.pasted)]
        error = world.run(logcat_since=logcat)
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("KDE Wallet is locked", str(error))
        self.assertEqual(world.calls.count("lock"), 2, "no step-4 lock")
        self.assertNotIn(("systemctl", "restart", dt.UNIT), world.calls)

    def test_a_notice_between_step_4s_lock_and_the_restart_fails(self):
        """C-N4: step 4's notice count is taken before its lock."""
        world = FakeSavedPinWorld()
        original = world.adb

        def adb(*args, **kwargs):
            out = original(*args, **kwargs)
            if args[-1] == "KEYCODE_SLEEP" and world.step == 3:
                world.notices.append(f"Unlock your {world.NAME}")
            return out
        error = world.run(adb=adb)
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("unlock notices after the restart", str(error))

    def test_read_alias_and_tray_click_vectors(self):
        """C-N4: the exact argument vectors."""
        calls = []

        def sh(*args, **kwargs):
            calls.append(args)
            return '{"type":"o","data":"/c"}'
        with patched(dt, sh=sh):
            dt.wallet_collection()
            dt.tray_click("org.kde.StatusNotifierItem-1-1", 103)
            dt.tray_click("org.kde.StatusNotifierItem-1-1", -5)
        self.assertEqual(calls[0], (
            "busctl", "--user", "--auto-start=no", "--json=short", "call",
            "org.freedesktop.secrets", "/org/freedesktop/secrets",
            "org.freedesktop.Secret.Service", "ReadAlias", "s", "default"))
        for args, cid in zip(calls[1:], ("103", "-5")):
            self.assertEqual(args, (
                "busctl", "--user", "call", "org.kde.StatusNotifierItem-1-1", "/MenuBar",
                "com.canonical.dbusmenu", "Event", "isvu", "--", cid, "clicked", "i", "0", "0"))

    def test_final_cleanup_runs_the_backstop_for_item_43(self):
        import ast
        tree = ast.parse((HERE / "device_test.py").read_text())
        final = next(n for n in ast.walk(tree)
                     if isinstance(n, ast.FunctionDef) and n.name == "final_cleanup")
        called = {c.func.id for c in ast.walk(final)
                  if isinstance(c, ast.Call) and isinstance(c.func, ast.Name)}
        self.assertIn("saved_pin_backstop", called)

    def test_monitor_and_clipboard_read_start_inside_the_try(self):
        """C8: a failing clipboard read still stops the monitor."""
        world = FakeSavedPinWorld()

        def klipper(*args):
            world.calls.append(("klipper",) + args[:1])
            if args[0] == "getClipboardContents":
                raise dt.Fail("klipper: no answer")
            return ""
        error = world.run(klipper=klipper)
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("monitor_stop", world.calls)
        self.assertNotIn(("klipper", "setClipboardContents"), world.calls)

    def test_record_is_compared_with_the_original(self):
        """C10: an owed delete there before the run is not the run's failure."""
        world = FakeSavedPinWorld()
        world.record["pin_rejected"] = True
        world.remember = 1  # refused: nothing changed, the record as found
        self.assertIn("off first", str(world.run()))
        world = FakeSavedPinWorld()
        world.record["pin_rejected"] = True
        self.assertIsNone(world.run())

    def test_phone_name_never_a_literal(self):
        """C7: from the record, else `lantern status`, else the serial."""
        with patched(dt, device_record=lambda serial=None: {"name": "Rec"},
                     phone_status=lambda serial=None: {"name": "Stat"}):
            self.assertEqual(dt.phone_label(), "Rec")
        with patched(dt, device_record=lambda serial=None: {},
                     phone_status=lambda serial=None: {"name": "Stat"}, SERIAL="S"):
            self.assertEqual(dt.phone_label(), "Stat")
        with patched(dt, device_record=lambda serial=None: {},
                     phone_status=lambda serial=None: {}, SERIAL="S"):
            self.assertEqual(dt.phone_label(), "S")
        text = " ".join(dt.STEPS["saved_pin_unlocks"])
        self.assertNotIn("edge 50 pro", text)
        for want in ("notification history", "leave the phone alone", "nothing is saved",
                     "toward", "lockout", "Unlock <phone>…"):
            self.assertIn(want, text)

    def test_wallet_collection_reads_the_alias(self):
        calls = []

        def sh(*args, **kwargs):
            calls.append(args)
            return '{"type":"o","data":"/org/freedesktop/secrets/collection/x"}'
        with patched(dt, sh=sh):
            self.assertEqual(dt.wallet_collection(), "/org/freedesktop/secrets/collection/x")
        self.assertIn("ReadAlias", calls[0])
        self.assertEqual(calls[0][-1], "default")
        with patched(dt, sh=lambda *a, **k: '{"type":"o","data":"/"}'):
            self.assertEqual(dt.wallet_collection(), "/")
        for bad in ("", "x", '{"type":"s","data":"/a"}'):
            with patched(dt, sh=lambda *a, b=bad, **k: b):
                self.assertIsNone(dt.wallet_collection())

        def fails(*a, **k):
            raise dt.Fail("busctl -> 1")
        with patched(dt, sh=fails):
            self.assertIsNone(dt.wallet_collection())
        seen = []

        def prop(*args, **kwargs):
            seen.append(args)
            return '{"type":"b","data":false}'
        with patched(dt, sh=prop):
            self.assertIs(dt.wallet_locked("/org/c/aliased"), False)
        self.assertIn("/org/c/aliased", seen[0])

    def test_no_literal_collection_path(self):
        """Item 10: the collection is always resolved through ReadAlias("default")."""
        text = (HERE / "device_test.py").read_text()
        self.assertNotIn("/org/freedesktop/secrets/collection", text)
        self.assertNotIn("kdewallet", text)

    def test_no_monitor_of_the_wallet_anywhere_in_a_call(self):
        """C9: on the whole source, so a call split over lines can't hide it."""
        import ast
        self.assertEqual(wallet_monitor_calls((HERE / "device_test.py").read_text()), [])
        split = ('sh("busctl", "--user",\n   "monitor",\n   WALLET)\n'
                 'subprocess.Popen(["busctl", "--user", "monitor",\n'
                 '                  "org.freedesktop.secrets"])\n')
        self.assertEqual(len(wallet_monitor_calls(split)), 2)
        self.assertTrue(ast)


def wallet_monitor_calls(text):
    """Calls anywhere in `text` (Python source) whose arguments, at any depth, include both a
    "monitor" string and the wallet (the name WALLET or a string naming the secrets service)."""
    import ast
    found = []
    for node in ast.walk(ast.parse(text)):
        if not isinstance(node, ast.Call):
            continue
        strings = [n.value for n in ast.walk(node)
                   if isinstance(n, ast.Constant) and isinstance(n.value, str)]
        names = [n.id for n in ast.walk(node) if isinstance(n, ast.Name)]
        if any("monitor" in s for s in strings) and (
                "WALLET" in names or any("secrets" in s for s in strings)):
            found.append(node.lineno)
    return found


REAL_REMEMBER_CLICK = dt.remember_click if hasattr(dt, "remember_click") else None


class SavedPinFix3Tests(unittest.TestCase):
    """Item 43, fix round 3 (E1-E3)."""

    def failing_run(self, world, mode, fail_from):
        """A `subprocess.run` for the suite's private subprocess module: a click of the Remember
        row (dbusmenu Event) succeeds in the fake world until click number `fail_from`, then
        exits 1 (`mode` "exit") or times out ("timeout"). Anything else is not expected."""
        clicks = []

        def run(args, **kwargs):
            if "Event" not in args:
                raise AssertionError(f"unexpected subprocess: {args}")
            clicks.append(args)
            if len(clicks) >= fail_from:
                if mode == "timeout":
                    raise subprocess.TimeoutExpired(args, kwargs.get("timeout", 20))
                return subprocess.CompletedProcess(args, 1, "", f"Call failed: {' '.join(args)}")
            world.tray_click(args[3], int(args[args.index("--") + 1]))
            return subprocess.CompletedProcess(args, 0, "", "")
        return run

    def assert_no_click_text(self, what, *texts):
        text = "\n".join(texts)
        for word in ("clicked", "com.canonical.dbusmenu", "Event", "busctl"):
            self.assertNotIn(word, text, what)

    def test_a_failed_remember_click_never_prints_its_command(self):
        """E1/(k): faked at `subprocess.run`, a click that exits 1 or times out, at step 1, in
        the item's cleanup and in the final backstop: the whole output (prints, notes, the FAIL
        text, the raised text with its chain) holds no part of the click's command."""
        import traceback
        self.assertIsNotNone(REAL_REMEMBER_CLICK, "device_test.remember_click")
        for mode in ("exit", "timeout"):
            for place, fail_from in (("step 1", 1), ("cleanup", 2)):
                with self.subTest(mode=mode, place=place):
                    world = FakeSavedPinWorld()
                    world.saved_unlocks = False  # the item fails, its cleanup runs
                    proxy = types.SimpleNamespace(**vars(dt.subprocess))
                    proxy.run = self.failing_run(world, mode, fail_from)
                    out = io.StringIO()
                    with contextlib.redirect_stdout(out):
                        error = world.run(remember_click=REAL_REMEMBER_CLICK,
                                          subprocess=proxy, REMEMBER_TRIES=2)
                    self.assertIsInstance(error, dt.Fail)
                    chain = "".join(traceback.format_exception(error))
                    fail_line = f"FAIL 43 saved_pin_unlocks: {type(error).__name__}: {error}"
                    self.assert_no_click_text(f"{mode} {place}", out.getvalue(), str(error),
                                              repr(error), chain, fail_line, *world.notes)
                    self.assertTrue(any("Remember row" in t for t in
                                        [str(error)] + world.notes), world.notes)
            with self.subTest(mode=mode, place="backstop"):
                world = FakeSavedPinWorld()
                world.remember, world.items = 1, 1
                proxy = types.SimpleNamespace(**vars(dt.subprocess))
                proxy.run = self.failing_run(world, mode, 1)
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    with world.patches(REMEMBER_ON=world.NAME, REMEMBER_TRIES=2,
                                       remember_click=REAL_REMEMBER_CLICK, subprocess=proxy):
                        lines = dt.saved_pin_backstop()
                self.assert_no_click_text(f"{mode} backstop", out.getvalue(), *lines,
                                          *world.notes)
                self.assertEqual(world.remember, 1)
                self.assertTrue(lines and "still on" in lines[0], lines)

    def test_remember_click_texts(self):
        """E1: what failed and how, nothing he could paste."""
        self.assertIsNotNone(REAL_REMEMBER_CLICK)
        for mode, want in (("exit", "exit 1"), ("timeout", "timed out")):
            world = FakeSavedPinWorld()
            proxy = types.SimpleNamespace(**vars(dt.subprocess))
            proxy.run = self.failing_run(world, mode, 1)
            with patched(dt, subprocess=proxy):
                with self.assertRaises(dt.Fail) as cm:
                    REAL_REMEMBER_CLICK("org.kde.StatusNotifierItem-1-1", 103)
            self.assertIn(want, str(cm.exception))
            self.assertIsNone(cm.exception.__cause__)
            self.assertTrue(cm.exception.__context__ is None
                            or cm.exception.__suppress_context__)
        seen = []
        proxy = types.SimpleNamespace(**vars(dt.subprocess))
        proxy.run = lambda args, **k: (seen.append(args),
                                       subprocess.CompletedProcess(args, 0, "", ""))[1]
        with patched(dt, subprocess=proxy):
            REAL_REMEMBER_CLICK("org.kde.StatusNotifierItem-1-1", 103)
        self.assertEqual(seen[0], [
            "busctl", "--user", "call", "org.kde.StatusNotifierItem-1-1", "/MenuBar",
            "com.canonical.dbusmenu", "Event", "isvu", "--", "103", "clicked", "i", "0", "0"])

    def test_every_remember_row_click_goes_through_one_place(self):
        """E1: the item and its helpers click the Remember row only through remember_click."""
        import ast
        tree = ast.parse((HERE / "device_test.py").read_text())
        users = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.FunctionDef) and node.name in (
                    "saved_pin_unlocks", "remember_off", "saved_pin_backstop"):
                for call in ast.walk(node):
                    if isinstance(call, ast.Call) and isinstance(call.func, ast.Name):
                        users.add((node.name, call.func.id))
        self.assertNotIn(("saved_pin_unlocks", "tray_click"), users)
        self.assertNotIn(("remember_off", "tray_click"), users)
        self.assertIn(("saved_pin_unlocks", "remember_click"), users)
        self.assertIn(("remember_off", "remember_click"), users)

    def test_cleanup_keeps_remember_on_while_an_item_is_left(self):
        """E2: the row reads off but lanternd's delete left the item: the item's cleanup leaves
        REMEMBER_ON set, so the backstop reports it."""
        world = FakeSavedPinWorld()
        world.saved_unlocks = False
        world.delete_fails = True
        error = world.run()
        self.assertIsInstance(error, dt.Fail)
        self.assertEqual(world.remember, 0)
        self.assertEqual(world.items, 1)
        self.assertEqual(world.remember_on_after, world.NAME)
        with world.patches(REMEMBER_ON=world.remember_on_after, REMEMBER_TRIES=2):
            lines = dt.saved_pin_backstop()
        self.assertEqual(len(lines), 1)
        self.assertIn("still in KDE Wallet", lines[0])

    def test_record_wait_is_a_module_constant(self):
        """E3: the fake world patches it small; the item uses it."""
        self.assertEqual(getattr(dt, "RECORD_WAIT", None), 15)
        import ast
        tree = ast.parse((HERE / "device_test.py").read_text())
        item = next(n for n in ast.walk(tree)
                    if isinstance(n, ast.FunctionDef) and n.name == "saved_pin_unlocks")
        self.assertIn("RECORD_WAIT", {n.id for n in ast.walk(item) if isinstance(n, ast.Name)})


REAL_WALLET = dict(wallet_collection=dt.wallet_collection, wallet_locked=dt.wallet_locked,
                   wallet_count=dt.wallet_count)


class SavedPinFinalTests(unittest.TestCase):
    """Item 43, final review (rule (r): F6, F3 = C-R3-1, F8)."""

    def wallet_sh(self, world, argv):
        """A `sh` for the real wallet helpers: answers the Secret Service from `world` and
        records every argument vector in `argv`; any other command is not expected."""
        import json as _json

        def sh(*args, timeout=20, check_rc=True, env=None):
            args = [str(a) for a in args]
            if dt.WALLET not in args:
                raise AssertionError(f"unexpected command: {args[:3]}")
            argv.append(args)
            if "ReadAlias" in args:
                return _json.dumps({"type": "o", "data": [world.collection]})
            if "Locked" in args:
                return _json.dumps({"type": "b", "data": world.wallet_is_locked})
            if "SearchItems" in args:
                return _json.dumps({"type": "aoao",
                                    "data": [[f"/item/{n}" for n in range(world.items)], []]})
            raise AssertionError(f"unexpected wallet call: {args}")
        return sh

    def test_a_locked_wallet_is_never_searched_in_cleanup_or_backstop(self):
        """F6: KDE Wallet closes during step 3 (the item fails there): the item's cleanup and
        the final backstop read `Locked` and search nothing; the backstop says a saved PIN may
        still be there. Every Secret Service call passes --auto-start=no."""
        world = FakeSavedPinWorld()
        world.saved_unlocks = False
        argv = []
        at_lock = []

        def close_wallet(step):
            world.wallet_is_locked = True
            at_lock.append(len(argv))
        world.after_result = close_wallet
        world.delete_fails = True  # lanternd could not delete either (the wallet is closed)
        over = dict(REAL_WALLET, sh=self.wallet_sh(world, argv))
        error = world.run(**over)
        self.assertIsInstance(error, dt.Fail)
        self.assertEqual(world.remember_on_after, world.NAME)
        with world.patches(REMEMBER_ON=world.remember_on_after, REMEMBER_TRIES=2, **over):
            lines = dt.saved_pin_backstop()
        self.assertTrue(at_lock, "the wallet closed during the run")
        later = argv[at_lock[0]:]
        self.assertTrue(any("Locked" in a for a in later), later)
        self.assertFalse([a for a in later if "SearchItems" in a], later)
        self.assertTrue(any("SearchItems" in a for a in argv[:at_lock[0]]), "searched while open")
        for a in argv:
            self.assertIn("--auto-start=no", a, a)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("may still be there", lines[0])
        self.assertIn(world.NAME, lines[0])

    def test_a_dead_tray_with_no_item_keeps_the_row_reported(self):
        """F3 = C-R3-1: the item fails before step 2's save (no wallet item), and the tray
        fails at every read in the item's cleanup and in the backstop: REMEMBER_ON stays set
        and the run ends with the "still on" WARNING, with no click command anywhere."""
        world = FakeSavedPinWorld()

        def no_pin(msg):
            world.calls.append("ask")
            world.tray_fails = 10 ** 6  # lanternd's tray is gone from here on
            raise dt.Fail("no PIN typed")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            error = world.run(ask=no_pin, REMEMBER_TRIES=2)
            self.assertIsInstance(error, dt.Fail)
            self.assertEqual(world.items, 0)
            self.assertEqual(world.remember, 1, "the row is still on")
            self.assertEqual(world.remember_on_after, world.NAME)
            with world.patches(REMEMBER_ON=world.remember_on_after, REMEMBER_TRIES=2):
                for line in dt.saved_pin_backstop():
                    print(f"WARNING: {line}")
        text = out.getvalue() + "\n".join(world.notes) + str(error)
        self.assertIn(f"WARNING: \"Remember {world.NAME}'s PIN\" is still on: untick it in "
                      f"Lantern's tray menu.", text)
        for word in ("clicked", "Event", "com.canonical.dbusmenu"):
            self.assertNotIn(word, text)

    def test_he_is_told_not_to_unlock_the_phone_himself(self):
        """F8: before step 2 he reads that, once the suite locks the phone, he unlocks it only
        through Lantern's dialog."""
        first = dt.STEPS["saved_pin_unlocks"][0]
        self.assertIn("Once the suite locks it, don't unlock it on the phone: only through "
                      "Lantern's dialog.", first)


# --- Plan 8a: the agent items (44-49) and McpClient ------------------------------------------

AGENT_ITEMS = {
    44: "agent_reads_settings_tree",
    45: "agent_taps_and_goes_back",
    46: "agent_types_into_test_screen",
    47: "his_input_pauses_the_agent",
    48: "agent_open_takes_no_focus",
    49: "ui_automation_in_use_by_another_tool",
    50: "agent_types_while_his_window_is_focused",
}


def _method_source(name):
    import ast
    import textwrap
    text = (HERE / "device_test.py").read_text()
    for node in ast.walk(ast.parse(text)):
        if isinstance(node, ast.FunctionDef) and node.name == name:
            return textwrap.dedent(ast.get_source_segment(text, node)), node
    raise AssertionError(f"no function {name}")


FAKE_LANTERN = r'''#!/usr/bin/env python3
import json, os, sys
with open(os.environ["FAKE_MCP_ARGV"], "w") as f:
    json.dump([os.path.basename(sys.argv[0])] + sys.argv[1:], f)
seen = []
for line in sys.stdin:
    msg = json.loads(line)
    seen.append(msg)
    with open(os.environ["FAKE_MCP_SEEN"], "w") as f:
        json.dump(seen, f)
    if "id" not in msg:
        continue
    if msg["method"] == "initialize":
        result = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                  "serverInfo": {"name": "lantern", "version": "0"}}
    elif msg["method"] == "tools/call":
        name = msg["params"]["name"]
        # A stray answer for another id first: the client must skip it.
        print(json.dumps({"jsonrpc": "2.0", "id": 9999, "result": {}}), flush=True)
        if name == "screenshot":
            result = {"content": [{"type": "image", "mimeType": "image/png", "data": "iVBORw0KGgo"},
                                  {"type": "text", "text": json.dumps({"window": 3, "width": 720,
                                                                       "height": 1440, "scale": 1})}],
                      "isError": False}
        elif name == "tap":
            result = {"content": [{"type": "text", "text": json.dumps(
                {"error": "user_active", "message": "m", "retry_ms": 900})}], "isError": True}
        else:
            result = {"content": [{"type": "text", "text": json.dumps(
                {"op": "phones", "phones": [], "echo": msg["params"]["arguments"]})}],
                "isError": False}
    else:
        result = {}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
'''


class AgentItemsTests(unittest.TestCase):
    def test_mcp_client_speaks_json_rpc(self):
        """The suite's McpClient runs `lantern mcp` (a fake `lantern` on a scratch PATH), sends
        one JSON-RPC line per request, matches answers by id and skips a stray one."""
        d = Path(tempfile.mkdtemp(dir=SCRATCH))
        fake = d / "bin" / "lantern"
        fake.parent.mkdir()
        fake.write_text(FAKE_LANTERN.replace("/usr/bin/env python3", PYTHON))
        fake.chmod(0o755)
        argv_file, seen_file = d / "argv.json", d / "seen.json"
        env = {"FAKE_MCP_ARGV": str(argv_file), "FAKE_MCP_SEEN": str(seen_file)}
        lantern = shutil.which("lantern", path=str(fake.parent))
        with patched(dt, subprocess=subprocess, LANTERN=lantern, LOG_DIR=d), \
                mock.patch.dict(os.environ, env):
            with dt.McpClient("selftest") as mcp:
                ok, body = mcp.call("list_phones", timeout=10)
                self.assertTrue(ok)
                self.assertEqual(body["op"], "phones")
                ok, body = mcp.call("open_app", timeout=10, serial="s", package="p")
                self.assertEqual(body["echo"], {"serial": "s", "package": "p"})
                ok, body = mcp.call("tap", timeout=10, window=3, x=1, y=2)
                self.assertFalse(ok)
                self.assertEqual(body["error"], "user_active")
                ok, body = mcp.call("screenshot", timeout=10, window=3)
                self.assertTrue(ok)
                self.assertEqual((body["png"], body["width"], body["scale"]),
                                 ("iVBORw0KGgo", 720, 1))
            self.assertIsNotNone(mcp.p.poll(), "the client left lantern mcp running")
        self.assertEqual(json.loads(argv_file.read_text()), ["lantern", "mcp"])
        seen = json.loads(seen_file.read_text())
        self.assertEqual(seen[0]["method"], "initialize")
        self.assertEqual(seen[0]["params"]["protocolVersion"], "2025-06-18")
        self.assertEqual(seen[1], {"jsonrpc": "2.0", "method": "notifications/initialized"})
        calls = [m for m in seen if m.get("method") == "tools/call"]
        self.assertEqual([m["params"]["name"] for m in calls],
                         ["list_phones", "open_app", "tap", "screenshot"])
        ids = [m["id"] for m in seen if "id" in m]
        self.assertEqual(ids, sorted(set(ids)), "ids reused or out of order")
        for m in seen:
            self.assertEqual(m["jsonrpc"], "2.0")

    def test_items_44_49_registered(self):
        for n, name in AGENT_ITEMS.items():
            self.assertEqual(dt.ITEMS.index(name) + 1, n, name)
            self.assertNotIn(name, dt.MANUAL, f"{name} is automatic")
            self.assertNotIn(name, dt.PAIR)
            self.assertNotIn(name, dt.EXPLICIT)
            self.assertNotIn(name, dt.STEPS, "an automatic item has no steps for Sahaj")
            self.assertIn(name, dt.default_items(manual=False, pair=False))
            self.assertTrue(callable(getattr(dt.Suite, name)))
        self.assertEqual(len(dt.ITEMS), 60)
        for name in dt.MANUAL:  # the manual ones keep their steps
            self.assertIn(name, dt.STEPS)
        suite = dt.Suite.__new__(dt.Suite)
        touched = []
        quiet = dict(wait_ready=lambda *a, **k: touched.append("wait_ready"),
                     status=lambda: touched.append("status") or {},
                     adb=lambda *a, **k: touched.append("adb"))
        # 48 refuses --nested and a locked desktop; 47 a locked desktop without --nested.
        for over, item, want in (
                (dict(NESTED=object(), desktop_locked=lambda: False), 48, "--nested"),
                (dict(NESTED=None, desktop_locked=lambda: True), 48, "unlock"),
                (dict(NESTED=object(), desktop_locked=lambda: False), 50, "--nested"),
                (dict(NESTED=None, desktop_locked=lambda: True), 50, "unlock"),
                (dict(NESTED=None, desktop_locked=lambda: True), 47, "--nested")):
            with patched(dt, **quiet, **over), self.assertRaises(dt.Fail) as cm:
                getattr(suite, AGENT_ITEMS[item])()
            self.assertIn(want, str(cm.exception))
            self.assertIn(f"item {item}", str(cm.exception))
        self.assertEqual(touched, [], "a refusal touched something first")
        self.assertIn("47", dt.LOCKED_WARNING)
        self.assertIn("48", dt.LOCKED_WARNING)
        self.assertIn("50", dt.LOCKED_WARNING)
        self.assertIn("52", dt.LOCKED_WARNING)
        self.assertIn("54", dt.LOCKED_WARNING)

    def test_item_44_reads_a11y_setting_without_writing(self):
        src = (HERE / "device_test.py").read_text()
        item, _ = _method_source("agent_reads_settings_tree")
        helper, _ = _method_source("a11y_enabled")
        self.assertIn("a11y_enabled()", item)
        self.assertIn('"settings", "get", "secure", "accessibility_enabled"', helper)
        for text in (item, helper):
            self.assertNotIn('"put"', text)
            self.assertNotRegex(text, r"settings\W+put")
        # Nothing in the agent part of the suite writes the setting.
        agent_part = src[src.index("# --- Plan 8a: the agent connection"):src.index("class Suite")]
        agent_items = src[src.index("# --- Plan 8a: AI agents"):src.index("\nITEMS = [")]
        for part in (agent_part, agent_items):
            self.assertNotIn('"put"', part)
            self.assertNotRegex(part, r"settings\W+put")

    def test_uiautomator_holder_is_found_by_pidof(self):
        item, _ = _method_source("ui_automation_in_use_by_another_tool")
        pids, _ = _method_source("uiautomator_pids")
        holder, _ = _method_source("start_holder")
        kill, _ = _method_source("kill_phone_pid")
        self.assertIn('"pidof", "uiautomator"', pids)
        self.assertIn("HOLDER_SHELL", holder)
        self.assertEqual(dt.HOLDER_SHELL, "echo $$; exec uiautomator events >/dev/null 2>&1")
        self.assertIn('"kill", str(pid)', kill)
        self.assertIn("hpid in uiautomator_pids()", item)
        self.assertIn("kill_phone_pid(hpid)", item)
        self.assertNotIn("kill_phone_pid(pid)", item)
        src = (HERE / "device_test.py").read_text()
        agent = src[src.index("# --- Plan 8a: the agent connection"):src.index("class Suite")]
        agent += src[src.index("# --- Plan 8a: AI agents"):src.index("\nITEMS = [")]
        for bad in ("pgrep", "pkill", "killall"):
            self.assertNotIn(bad, agent)

    def test_agent_items_leave_nothing(self):
        """Each item's cleanup runs inside cleanup_block, through `cleanup`'s separately guarded
        steps: it closes the windows it opened (and stops lantern mcp); 46 and 47 disable the
        test screen; 47 closes his window; 49 kills the holder it started."""
        import ast
        for name in AGENT_ITEMS.values():
            text, node = _method_source(name)
            tries = [n for n in ast.walk(node) if isinstance(n, ast.Try) and n.finalbody]
            self.assertEqual(len(tries), 1, name)
            fin = tries[0].finalbody
            self.assertEqual(len(fin), 1, name)
            self.assertIsInstance(fin[0], ast.With, name)
            self.assertEqual(fin[0].items[0].context_expr.func.id, "cleanup_block", name)
            body = ast.unparse(fin[0])
            self.assertIn("cleanup(ok", body, name)
            self.assertIn("agent_window_steps(lambda: mcp, wins)", body, name)
            screen = "test_activity(False)" in body
            self.assertEqual(screen, name in ("agent_types_into_test_screen",
                                              "his_input_pauses_the_agent",
                                              "agent_types_while_his_window_is_focused"), name)
            self.assertEqual("stop_holders" in body,
                             name == "ui_automation_in_use_by_another_tool", name)
            self.assertEqual("his.kill()" in body, name in ("his_input_pauses_the_agent",
                                                            "agent_types_while_his_window_is_focused"),
                             name)
            # Nothing is started before the try.
            first = node.body.index(tries[0]) if tries[0] in node.body else None
            self.assertIsNotNone(first, name)
            for stmt in node.body[:first]:
                src = ast.unparse(stmt)
                for started in ("McpClient(", "Window(", "start_holder(", "agent_open("):
                    self.assertNotIn(started, src, f"{name} starts something before its try")
        entries = [{"serial": "s", "pkg": dt.SETTINGS, "before": [], "lanternd": "1"},
                   {"serial": "s", "pkg": dt.COMPANION, "before": [3], "lanternd": "1"}]
        steps = dt.agent_window_steps(lambda: None, entries)
        self.assertEqual([w for w, _ in steps], [f"close new {dt.SETTINGS} windows",
                                                 f"close new {dt.COMPANION} windows",
                                                 "stop lantern mcp"])
        # The final cleanup is the backstop: windows lanternd opened for an agent item, the
        # holders item 49 started, the test screen after 46 and 47.
        final, _ = _method_source("final_cleanup")
        self.assertIn("stop_agent_windows()", final)
        self.assertIn("stop_holders()", final)
        for name in ("agent_types_into_test_screen", "his_input_pauses_the_agent",
                     "agent_types_while_his_window_is_focused"):
            self.assertIn(f'"{name}"', final)

    def test_pure_helpers(self):
        self.assertEqual(dt.video_size(720, 1440), (720, 1440))
        self.assertEqual(dt.video_size(721, 1447), (720, 1440))
        self.assertEqual(dt.video_size(10, 10), (10, 10))
        import base64
        png = base64.b64encode(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x02\xd0"
                               b"\x00\x00\x05\xa0\x08\x02\x00\x00\x00" + b"x" * 40).decode()
        self.assertEqual(dt.png_size(png), (720, 1440))
        self.assertIsNone(dt.png_size(base64.b64encode(b"GIF89a" + b"x" * 40).decode()))
        dump = ("WINDOW MANAGER DISPLAY CONTENTS\n  Display: mDisplayId=7 rootTasks=1\n"
                "    mFocusedApp=ActivityRecord{x u0 seven}\n"
                "  Display: mDisplayId=0 rootTasks=3\n"
                "    mFocusedApp=ActivityRecord{y u0 zero}\n")
        self.assertEqual(dt.focused_app_display0(dump), "mFocusedApp=ActivityRecord{y u0 zero}")
        self.assertIsNone(dt.focused_app_display0(dump.split("  Display: mDisplayId=0")[0]))
        top = {"a", "b", "c", "d", "e", "f", "g", "h", "i", "j"}
        self.assertFalse(dt.page_changed(top, top))
        self.assertFalse(dt.page_changed(top - {"a", "b"} | {"x"}, top))
        self.assertTrue(dt.page_changed({"a", "x", "y"}, top))
        self.assertTrue(dt.top_page_again(top - {"a"} | {"z"}, top))
        self.assertFalse(dt.top_page_again(top - {"a", "b"}, top))
        self.assertFalse(dt.page_changed(set(), set()))
        tree = {"elements": [{"id": "1:0", "flags": []},
                             {"id": "1:1", "text": "Storage", "flags": ["clickable"]},
                             {"id": "1:2", "text": "Battery", "desc": "d", "flags": ["editable"]}]}
        self.assertEqual(dt.element_with_text(tree, dt.TARGETS), "1:2")
        self.assertEqual(dt.element_with_text(tree, ("Storage",)), "1:1")
        self.assertIsNone(dt.element_with_text(tree, ("Wi-Fi",)))
        tree["elements"][2]["offscreen"] = True
        self.assertEqual(dt.element_with_text(tree, dt.TARGETS), "1:2")
        self.assertEqual(dt.element_with_text(tree, dt.TARGETS, visible=True), "1:1")
        tree["elements"][1]["offscreen"] = True
        self.assertIsNone(dt.element_with_text(tree, dt.TARGETS, visible=True))
        for e in tree["elements"]:
            e.pop("offscreen", None)
        self.assertEqual(dt.editable_element(tree), "1:2")
        self.assertEqual(dt.tree_texts(tree), {"Storage", "Battery", "d"})
        procs = {10: ["/x/lantern", "open", "--phone", "20e9318", "--", dt.SETTINGS],
                 11: ["/x/lantern", "open", "--phone", "other", "--", dt.SETTINGS],
                 12: ["/x/lantern", "open", dt.SETTINGS],
                 13: ["/x/lantern", "open", "--phone", "20e9318", "--", dt.COMPANION]}
        with patched(dt, SERIAL="20e9318"):
            self.assertEqual(list(dt.lantern_open_pids(procs, dt.SETTINGS)), [10])


class FakeChild:
    """A local child process (the holder's `adb shell`): running until terminated/killed."""

    def __init__(self):
        self.reaped = False
        self.signals = []

    def poll(self):
        return 0 if self.reaped else None

    def terminate(self):
        self.signals.append("TERM")

    def kill(self):
        self.signals.append("KILL")

    def wait(self, timeout=None):
        self.reaped = True
        return 0


class FakeAgentWorld:
    """Items 44-49 against fakes: `lantern mcp` (a fake McpClient that answers from the world),
    the phone (accessibility_enabled, logcat, uiautomator pids), lanternd's status, KWin. By
    default every item passes. `calls` records every outside effect in order."""

    SETTINGS_TEXTS = [f"Lantern test {i}" for i in range(48)] + ["Battery", "Storage"]

    def __init__(self):
        self.calls = []
        self.a11y = "0"
        self.attached_until = 0.0
        # F2: the rotation keys as Android keeps them, and what they read while Lantern is
        # attached (his auto-rotate change during an attach: the detach puts the old one back).
        self.rotation = {"accelerometer_rotation": "1", "user_rotation": "0"}
        self.rotation_attached = {}
        self.windows = {}  # win -> pkg
        self.next_win = 7
        self.page = "top"
        self.logcat = []  # (tag, message)
        self.holder_running = False
        self.uia_pids = set()
        self.foreign_after_start = set()  # another tool's uiautomator appearing with the holder
        self.holders = []  # every local holder child started
        self.dump_out = f"UI hierchary dumped to: {dt.UI_DUMP_44}\n"
        self.state_path = Path(tempfile.mkdtemp(dir=SCRATCH)) / "state.json"
        self.lanternd = "1000"
        self.active = "org.kde.konsole"
        self.paused_until = 0.0
        self.his = None
        self.his_killed = False  # set by a test whose his window records its kill
        self.refuse = {}  # tool -> body: answered as an error
        self.texts = list(self.SETTINGS_TEXTS)
        # Item 45: texts whose rows are below the window (read_tree marks them offscreen, a tap
        # on them is refused `outside`) until `scrolls_to_show` scrolls with dy < 0 happened.
        self.offscreen = set()
        # Texts the list doesn't lay out at all (not even offscreen, as a RecyclerView may not
        # below the fold) until the same scrolls happened.
        self.unlaid = set()
        self.scrolls_to_show = 0
        # Item 50: the phone's focused display (his window's is HIS_DISPLAY), and what reads it
        # after the agent's open and after the type (None: always his window's).
        self.top_reads = None
        # Item 50: the phone's clock (s, ms precision), read through phone_now_ms; each read
        # moves it on 0.25 s.
        self.clock = 100.0

    HIS_DISPLAY = 54

    def phone_ms(self, serial=None):
        self.calls.append(("phone now",))
        at = self.clock
        self.clock += 0.25
        return at

    def top_focused(self):
        self.calls.append(("top focused",))
        if self.top_reads is not None:
            return self.top_reads(self)
        return self.HIS_DISPLAY if self.active == "lantern." + dt.SETTINGS else 0

    def _offscreen_ids(self):
        return {f"1:{i}" for i, t in enumerate(self.texts) if t in self.offscreen}

    # -- the fake lantern mcp
    def mcp_call(self, name, args):
        self.calls.append(("mcp", name, dict(args)))
        if name in self.refuse:
            return False, self.refuse[name]
        win = args.get("window")
        if name == "open_app":
            for w, pkg in self.windows.items():
                if pkg == args["package"]:
                    return True, {"op": "opened", "win": w, "reused": True}
            w = self.next_win
            self.next_win += 1
            self.windows[w] = args["package"]
            return True, {"op": "opened", "win": w, "reused": False}
        if name == "close_window":
            self.windows.pop(win, None)
            return True, {"op": "closed", "win": win}
        if name == "list_windows":
            return True, {"op": "windows", "windows": [
                {"win": w, "serial": "20e9318", "pkg": p, "user": 0, "label": None, "w": 721,
                 "h": 1447, "opened": True} for w, p in self.windows.items()]}
        if name == "read_tree":
            if self.holder_running:
                return False, {"error": "ui_in_use",
                               "message": "UiAutomation is in use by another tool"}
            self.attached_until = time.monotonic() + 0.03
            self.logcat.append(("lantern", "ui: attached"))
            self.logcat.append(("lantern", "ui: detached"))
            if self.windows.get(win) == dt.COMPANION:
                els = [{"id": "1:0", "flags": []},
                       {"id": "1:1", "flags": ["editable", "clickable"], "text": ""}]
            elif self.page == "top":
                els = [{"id": f"1:{i}", "text": t, "flags": ["clickable"],
                        "bounds": [0, 20 * i, 721, 20 * i + 20]}
                       for i, t in enumerate(self.texts) if t not in self.unlaid]
                for e in els:
                    if e["text"] in self.offscreen:
                        e["bounds"] = [0, 0, 0, 0]
                        e["offscreen"] = True
            else:
                els = [{"id": "2:0", "text": "Lantern test sub", "flags": []}]
            return True, {"window": win, "snapshot": 1, "width": 721, "height": 1447,
                          "truncated": False, "elements": els}
        if name == "scroll":
            if args.get("dy", 0) < 0:
                self.scrolls_to_show -= 1
                if self.scrolls_to_show <= 0:
                    self.offscreen = set()
                    self.unlaid = set()
            return True, {"op": "done", "win": win, "w": 721, "h": 1447}
        if name in ("tap", "type_text", "press_key"):
            if time.monotonic() < self.paused_until:
                return False, {"error": "user_active", "message": "his input", "retry_ms": 100}
            if name == "tap" and args.get("element") in self._offscreen_ids():
                return False, {"error": "outside",
                               "message": "the element has no visible area in the window "
                                          "(read_tree marks it offscreen); scroll it into view "
                                          "and read the tree again"}
            if name == "tap" and self.windows.get(win) == dt.SETTINGS and self.page == "top":
                self.page = "sub"
            if name == "press_key":
                self.page = "top"
            if name == "type_text":
                # Amendment 21: the helper sets the field through UI automation and logs the
                # outcome by window; the keyboard commits nothing.
                self.logcat.append(("LanternTest", f"text={args['text']}"))
                self.logcat.append(("lantern", f"ui: type win={win} done ms=3"))
            return True, {"op": "done", "win": win, "w": 721, "h": 1447}
        if name == "screenshot":
            import base64
            png = base64.b64encode(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x02\xd0"
                                   b"\x00\x00\x05\xa0" + b"x" * 30).decode()
            return True, {"window": win, "width": 720, "height": 1440, "scale": 1, "png": png}
        raise AssertionError(f"unexpected tool {name}")

    def adb(self, *args, timeout=20, serial=None):
        self.calls.append(("adb",) + args)
        if args[:3] == ("shell", "settings", "get"):
            attached = time.monotonic() < self.attached_until
            key = args[4]
            if key == "accessibility_enabled":
                return "1\n" if attached else f"{self.a11y}\n"
            if attached and key in self.rotation_attached:
                return f"{self.rotation_attached[key]}\n"
            return f"{self.rotation[key]}\n"
        if args[:3] == ("shell", "dumpsys", "window"):
            return "  Display: mDisplayId=0\n    mFocusedApp=ActivityRecord{launcher}\n"
        if args[:2] == ("shell", "uiautomator"):
            return self.dump_out
        if args[:2] == ("shell", "rm"):
            return ""
        if args[:2] == ("shell", "kill"):
            self.uia_pids.discard(int(args[2]))
            self.holder_running = 4242 in self.uia_pids
            return ""
        raise AssertionError(f"unexpected adb {args}")

    def patches(self, **extra):
        world = self

        class Mcp:
            def __init__(self, tag):
                world.calls.append(("mcp start", tag))
                self.closed = False

            def start(self):
                pass

            def call(self, name, timeout=None, **args):
                return world.mcp_call(name, args)

            def close(self):
                world.calls.append(("mcp close",))

        class Holder:
            def __init__(self):
                self.reaped = False

            def poll(self):
                return 0 if self.reaped or not world.holder_running else None

            def terminate(self):
                world.calls.append(("holder terminate",))

            def kill(self):
                world.calls.append(("holder kill",))

            def wait(self, t=None):
                self.reaped = True
                world.calls.append(("holder reaped",))
                return 0

        def start_holder():
            world.calls.append(("start holder",))
            world.holder_running = True
            world.uia_pids = world.uia_pids | {4242} | world.foreign_after_start
            holder = Holder()
            world.holders.append(holder)
            dt.HOLDERS.append(holder)
            dt.HOLDER_PIDS.add(4242)
            return holder, 4242

        class His:
            def __init__(self, pkg, tag, debug_input=None, phone=None):
                world.calls.append(("his window", pkg, phone, debug_input))
                world.his = self
                self.t0 = time.time()
                if debug_input:  # his steps (item 47) pause the agent; item 50's window has none
                    world.paused_until = time.monotonic() + 0.4
                self.p = types.SimpleNamespace(poll=lambda: None)

            def find(self, event, after=None):
                opened = {"phone_display": str(world.HIS_DISPLAY)}
                return [(0, opened)] if event == "opened" else []

            def lines(self):
                return []

            def kill(self):
                world.calls.append(("his kill",))

        def kwin_on(pkg, js, name, serial=None, **subst):
            if js is dt.ACTIVATE:
                world.calls.append(("activate", pkg))
                world.active = "lantern." + pkg
                return ["activated"]
            return ["count=1"]

        def status():
            return {"serial": "20e9318", "companion": "ready", "state": "ready",
                    "windows": [{"id": w, "pkg": p, "user": 0, "phone": "20e9318"}
                                for w, p in self.windows.items()]}

        p = dict(McpClient=Mcp, adb=self.adb, start_holder=start_holder, Window=His,
                 status=status, wait_ready=lambda *a, **k: None, phone_now=lambda *a: 0,
                 logcat_since=lambda since, tags, serial=None: [
                     (e[2] if len(e) > 2 else 0, e[1]) for e in self.logcat if e[0] in tags],
                 phone_now_ms=self.phone_ms,
                 test_activity=lambda on, serial=None: self.calls.append(("test screen", on)),
                 test_activity_listed=lambda serial=None: True,
                 uiautomator_pids=lambda serial=None: set(self.uia_pids),
                 proc_cmdlines=lambda: {},
                 desktop_locked=lambda: False, NESTED=None, SERIAL="20e9318",
                 active_class=lambda: self.active,
                 kwin_on=kwin_on, app_id_of=lambda pkg, serial=None: "lantern." + pkg,
                 top_focused_display=lambda serial=None: self.top_focused(),
                 HOLD_WAIT=0.6, HOLD_FOR=0.3, HOLD_EVERY=0.05,
                 debug_steps_sent=lambda w: [w.t0 + 0.05 * i for i in range(4)],
                 A11Y_SETTLE=0.1, A11Y_DURING=1.0, UI_RELEASED_AFTER=0.05, HIS_QUIET=0.6,
                 A11Y_ORIGINAL=None, LAST_TREE_READ=None, HOLDER_PIDS=set(), HOLDERS=[],
                 suite_state_file=lambda: self.state_path, lanternd_pid=lambda: self.lanternd,
                 HIS_SETTLE=0.05, KEPT_WAIT=0.3, KEPT_CONFIRM=0.05, LAST_SYNTHETIC_STEP=None)
        p.update(extra)
        return patched(dt, **p)


class AgentFlowTests(unittest.TestCase):
    def run_item(self, n, world=None, **extra):
        world = world or FakeAgentWorld()
        out = io.StringIO()
        with world.patches(**extra), contextlib.redirect_stdout(out):
            error = None
            try:
                getattr(dt.Suite.__new__(dt.Suite), AGENT_ITEMS[n])()
            except dt.Fail as e:
                error = e
        return world, error, out.getvalue()

    def test_every_item_passes_against_the_fake_world(self):
        for n in AGENT_ITEMS:
            world, error, out = self.run_item(n)
            self.assertIsNone(error, f"item {n}: {error}")
            # Each item closed what it opened and stopped its lantern mcp.
            self.assertEqual(world.windows, {}, f"item {n} left a window")
            self.assertIn(("mcp close",), world.calls, n)
            # Tree texts are never printed.
            for t in FakeAgentWorld.SETTINGS_TEXTS:
                self.assertNotIn(t, out, f"item {n} printed a tree text")

    def test_item_44_judges_the_setting(self):
        world, error, _ = self.run_item(44)
        self.assertIsNone(error)
        gets = [c for c in world.calls if c[:3] == ("adb", "shell", "settings")]
        self.assertTrue(all(c[3] == "get" for c in gets))
        a11y, rot = "accessibility_enabled", ("accelerometer_rotation", "user_rotation")
        # before, the run's original, the rotation keys before (F2), during, after, then the
        # end check: all three, read again to confirm.
        self.assertEqual([c[5] for c in gets],
                         [a11y, a11y, *rot, a11y, a11y, a11y, *rot, a11y, *rot])
        # Still attached after the settle time: fails.
        world = FakeAgentWorld()
        real = world.mcp_call

        def attached(name, args):
            r = real(name, args)
            world.attached_until = time.monotonic() + 60
            return r
        world.mcp_call = attached
        _, error, _ = self.run_item(44, world)
        self.assertIn("want '0'", str(error))
        # Never attached: fails.
        world = FakeAgentWorld()
        real2 = world.mcp_call

        def never(name, args):
            r = real2(name, args)
            world.attached_until = 0
            return r
        world.mcp_call = never
        _, error, _ = self.run_item(44, world)
        self.assertIn("want 1", str(error))
        # No dump was made before that failure: nothing to delete (a dump made is deleted:
        # LeftoverFix1Tests).
        self.assertNotIn(("adb", "shell", "rm", "-f", dt.UI_DUMP_44), world.calls)
        # A text in the helper's log fails without printing it.
        world = FakeAgentWorld()
        world.logcat.append(("lantern", "leak Battery here"))
        _, error, out = self.run_item(44, world)
        self.assertIn("hold element text", str(error))
        self.assertNotIn("Battery", str(error) + out)
        # Too few elements.
        world = FakeAgentWorld()
        world.texts = ["Battery"]
        _, error, _ = self.run_item(44, world)
        self.assertIn("at least 50", str(error))

    def test_item_45_touches_nothing_without_a_target(self):
        world = FakeAgentWorld()
        world.texts = [t for t in world.texts if t not in dt.TARGETS]
        world, error, _ = self.run_item(45, world)
        self.assertIn("nothing was tapped", str(error))
        self.assertFalse([c for c in world.calls if c[:2] in (("mcp", "tap"),
                                                              ("mcp", "press_key"))])
        self.assertEqual(world.windows, {})

    def test_item_45_scrolls_when_the_list_lays_out_no_rows_below_the_window(self):
        """A list that lays out no rows below the fold lists neither target at all, not even
        offscreen: the item scrolls as for offscreen rows, and if neither ever appears its
        failure line says they are not in the tree at all (not "not on the top page")."""
        world = FakeAgentWorld()
        world.unlaid = set(dt.TARGETS)
        world.scrolls_to_show = 2
        world, error, _ = self.run_item(45, world)
        self.assertIsNone(error)
        self.assertEqual(len([c for c in world.calls if c[:2] == ("mcp", "scroll")]), 2)
        taps = [c[2] for c in world.calls if c[:2] == ("mcp", "tap")]
        self.assertEqual([t["element"] for t in taps], ["1:48"])
        # Never laid out: a clear failure line after the scrolls, nothing tapped.
        world = FakeAgentWorld()
        world.unlaid = set(dt.TARGETS)
        world.scrolls_to_show = 99
        world, error, _ = self.run_item(45, world)
        self.assertIn("neither Battery nor Storage is in Settings' tree at all", str(error))
        self.assertIn(f"after {dt.SCROLLS_45} scrolls", str(error))
        self.assertIn("lays out no rows below the window", str(error))
        self.assertNotIn("top page", str(error))
        self.assertNotIn("still offscreen", str(error))
        self.assertFalse([c for c in world.calls if c[:2] in (("mcp", "tap"),
                                                              ("mcp", "press_key"))])
        self.assertEqual(world.windows, {})

    def test_item_45_taps_battery_first_and_checks_display_0(self):
        world, error, _ = self.run_item(45)
        self.assertIsNone(error)
        taps = [c for c in world.calls if c[:2] == ("mcp", "tap")]
        self.assertEqual(taps[0][2]["element"], "1:48")  # Battery, before Storage
        # Display 0's focus changing fails.
        world = FakeAgentWorld()
        seen = []
        real = world.adb

        def adb(*args, **kw):
            if args[:3] == ("shell", "dumpsys", "window"):
                seen.append(1)
                return f"  Display: mDisplayId=0\n    mFocusedApp=ActivityRecord{{{len(seen)}}}\n"
            return real(*args, **kw)
        _, error, _ = self.run_item(45, world, adb=adb)
        self.assertIn("display 0's focused app changed", str(error))

    def test_item_45_checks_display_0_across_its_scrolls(self):
        """The scrolls are inside item 45's display-0 check: display 0's focused app is read
        before the first scroll, so a change the scrolls make fails the item."""
        world = FakeAgentWorld()
        world.offscreen = set(dt.TARGETS)
        world.scrolls_to_show = 2
        real = world.adb

        def adb(*args, **kw):
            if args[:3] == ("shell", "dumpsys", "window"):
                n = len([c for c in world.calls if c[:2] == ("mcp", "scroll")])
                return f"  Display: mDisplayId=0\n    mFocusedApp=ActivityRecord{{{min(n, 1)}}}\n"
            return real(*args, **kw)
        world, error, _ = self.run_item(45, world, adb=adb)
        self.assertIn("display 0's focused app changed", str(error))
        self.assertFalse([c for c in world.calls if c[:2] == ("mcp", "tap")])
        # Unchanged across the scrolls: the item passes (the same fake without the change).
        world = FakeAgentWorld()
        world.offscreen = set(dt.TARGETS)
        world.scrolls_to_show = 2
        world, error, _ = self.run_item(45, world)
        self.assertIsNone(error)

    def test_item_45_scrolls_an_offscreen_target_into_view(self):
        """Acceptance 26 Nov: in a 702-high window Battery was in the tree but below the
        window, and the item tapped it (`outside`). It never taps an offscreen element: it
        scrolls the content up (dy < 0) at the window's centre until a target shows."""
        world = FakeAgentWorld()
        world.offscreen = set(dt.TARGETS)
        world.scrolls_to_show = 2
        world, error, _ = self.run_item(45, world)
        self.assertIsNone(error)
        scrolls = [c[2] for c in world.calls if c[:2] == ("mcp", "scroll")]
        self.assertEqual(len(scrolls), 2)
        for s in scrolls:
            self.assertLess(s["dy"], 0)
            self.assertEqual((s["x"], s["y"]), (721 // 2, 1447 // 2))
        taps = [c[2] for c in world.calls if c[:2] == ("mcp", "tap")]
        self.assertEqual([t["element"] for t in taps], ["1:48"])  # Battery, once visible
        # The first tap comes after the last scroll.
        kinds = [c[1] for c in world.calls if c[0] == "mcp" and c[1] in ("scroll", "tap")]
        self.assertEqual(kinds, ["scroll", "scroll", "tap"])

    def test_item_45_prefers_a_visible_target_and_fails_when_none_shows(self):
        # Battery offscreen, Storage on-screen: Storage is tapped and nothing scrolls.
        world = FakeAgentWorld()
        world.offscreen = {"Battery"}
        world.scrolls_to_show = 99
        world, error, _ = self.run_item(45, world)
        self.assertIsNone(error)
        self.assertFalse([c for c in world.calls if c[:2] == ("mcp", "scroll")])
        taps = [c[2] for c in world.calls if c[:2] == ("mcp", "tap")]
        self.assertEqual([t["element"] for t in taps], ["1:49"])
        # Neither ever shows: the item fails after its scrolls, never tapping.
        world = FakeAgentWorld()
        world.offscreen = set(dt.TARGETS)
        world.scrolls_to_show = 99
        world, error, _ = self.run_item(45, world)
        self.assertIn("still offscreen", str(error))
        self.assertEqual(len([c for c in world.calls if c[:2] == ("mcp", "scroll")]),
                         dt.SCROLLS_45)
        self.assertFalse([c for c in world.calls if c[:2] in (("mcp", "tap"),
                                                              ("mcp", "press_key"))])
        self.assertEqual(world.windows, {})

    def test_item_46_types_and_disables_the_screen(self):
        world, error, out = self.run_item(46)
        self.assertIsNone(error)
        types_ = [c for c in world.calls if c[:2] == ("mcp", "type_text")]
        self.assertEqual(types_[0][2]["text"], dt.TEXT_46)
        self.assertEqual([c for c in world.calls if c[0] == "test screen"],
                         [("test screen", True), ("test screen", False)])
        self.assertIn("through UI automation: `ui: type win=7 done`, no keyboard commit", out)
        # A failure still disables the screen and closes the window.
        world = FakeAgentWorld()
        world.refuse["type_text"] = {"error": "no_field", "message": "m"}
        world, error, _ = self.run_item(46, world)
        self.assertIn("no_field", str(error))
        self.assertEqual(world.calls[-1], ("test screen", False))
        self.assertEqual(world.windows, {})
        # The typed text in the helper's log fails.
        world = FakeAgentWorld()
        world.logcat.append(("LanternCompanion", f"ime {dt.TEXT_46}"))
        _, error, _ = self.run_item(46, world)
        self.assertIn("hold the typed text", str(error))

    def test_item_46_needs_the_text_through_ui_automation(self):
        """Fix 6 (amendment 21): the text must come through UI automation: the helper's
        `ui: type win=<win> done` line, and no keyboard commit by the companion."""
        # The text arrives but the helper logged no done type for that window.
        world = FakeAgentWorld()
        real = world.mcp_call

        def no_line(name, args):
            r = real(name, args)
            if name == "type_text":
                world.logcat[:] = [e for e in world.logcat if not e[1].startswith("ui: type")]
                world.logcat.append(("lantern", "ui: type win=99 done ms=3"))
            return r
        world.mcp_call = no_line
        world, error, _ = self.run_item(46, world)
        self.assertIn("did not come through UI automation", str(error))
        self.assertEqual(world.calls[-1], ("test screen", False))
        self.assertEqual(world.windows, {})
        # The keyboard committed during the type.
        world = FakeAgentWorld()
        real2 = world.mcp_call

        def commits(name, args):
            r = real2(name, args)
            if name == "type_text":
                world.logcat.append(("LanternCompanion", "ime op=commit ok=true len=18"))
            return r
        world.mcp_call = commits
        _, error, _ = self.run_item(46, world)
        self.assertIn("went through the keyboard", str(error))

    def test_item_47_tap_refused_during_his_input_then_through(self):
        world, error, _ = self.run_item(47)
        self.assertIsNone(error)
        taps = [c for c in world.calls if c[:2] == ("mcp", "tap")]
        self.assertEqual(len(taps), 2)
        his = [c for c in world.calls if c[0] == "his window"][0]
        self.assertEqual(his[1:], (dt.SETTINGS, "20e9318", dt.HIS_STEPS))
        self.assertIn(("his kill",), world.calls)
        # Under --nested his window gets `focus;` first.
        world, error, _ = self.run_item(47, NESTED=object(),
                                        debug_steps_sent=lambda w: [w.t0 + 0.05 * i
                                                                    for i in range(5)])
        self.assertIsNone(error)
        his = [c for c in world.calls if c[0] == "his window"][0]
        self.assertEqual(his[3], "focus;" + dt.HIS_STEPS)
        # A tap that is not refused fails (the pause is not vacuous).
        np_world = FakeAgentWorld()
        real = np_world.mcp_call

        def no_pause(name, args):
            np_world.paused_until = 0
            return real(name, args)
        np_world.mcp_call = no_pause
        world, error, _ = self.run_item(47, np_world)
        self.assertIn("not refused user_active", str(error))
        self.assertIn(("his kill",), world.calls)
        self.assertEqual(world.calls[-1], ("test screen", False))
        # A Settings window already open: refused before anything opens.
        world = FakeAgentWorld()
        world.windows = {3: dt.SETTINGS}
        world, error, _ = self.run_item(47, world)
        self.assertIn("already has a Lantern window", str(error))
        self.assertFalse([c for c in world.calls if c[0] in ("his window", "mcp start")])

    def test_item_48_refuses_an_open_settings_and_judges_the_focus(self):
        world = FakeAgentWorld()
        world.windows = {3: dt.SETTINGS}
        world, error, _ = self.run_item(48, world)
        self.assertIn("reuse proves nothing", str(error))
        self.assertFalse([c for c in world.calls if c[0] == "mcp start"])
        world, error, _ = self.run_item(48)
        self.assertIsNone(error)
        self.assertIn(("mcp", "close_window", {"window": 7}), world.calls)
        # The active window changing fails, and the window is still closed.
        world = FakeAgentWorld()
        reads = iter(["a", "b"])
        world, error, _ = self.run_item(48, world, active_class=lambda: next(reads))
        self.assertIn("took the keyboard focus", str(error))
        self.assertEqual(world.windows, {})

    def test_item_50_flow_judges_both_focus_checks_and_the_text(self):
        """Fix 5 (c): his window opened as he does, made KWin's active one; (a) the phone's
        focused display is his window's again after the agent's open and holds; (b) the agent's
        text reaches the test screen; his focus is back after the type; cleanup closes his window
        and the agent's and disables the test screen."""
        world, error, out = self.run_item(50)
        self.assertIsNone(error)
        self.assertIn(("his window", dt.SETTINGS, "20e9318", None), world.calls)
        self.assertIn(("activate", dt.SETTINGS), world.calls)
        names = [c[1] for c in world.calls if c[0] == "mcp"]
        self.assertEqual(names[names.index("open_app"):],
                         ["open_app", "read_tree", "tap", "type_text", "list_windows",
                          "close_window"])
        # His window is activated before the agent's open, and the open comes after the phone's
        # focus reads his window's display.
        first_open = world.calls.index(("mcp", "open_app", {"serial": "20e9318",
                                                            "package": dt.COMPANION}))
        self.assertLess(world.calls.index(("activate", dt.SETTINGS)), first_open)
        self.assertLess(world.calls.index(("top focused",)), first_open)
        self.assertIn("(a) the phone's focus is his window's", out)
        self.assertIn(f"(b) LanternTest: text={dt.TEXT_50}", out)
        self.assertIn(("his kill",), world.calls)
        self.assertEqual(world.calls[-1], ("test screen", False))
        self.assertEqual(world.windows, {})

    def test_item_50_reads_the_log_from_before_his_window_and_records_the_timeline(self):
        """Fix 5 round 1 (Important 2): the phone's clock (ms) is read before his window opens
        (the log is read from there), and the focused display is read and timed after his window
        is active, after the agent's open, after the tap, immediately before the type, right
        after it and after the type's restore (fix 6 round 1: the type moves the phone's focus and
        lanternd hands it back; the tap's restore is waited for before the type). Minor 4: the
        "after the agent's open" mark is taken after (a)'s wait, so (a)'s limit runs from KWin
        listing the agent's window, not from after the mark's reads."""
        world, error, out = self.run_item(50)
        self.assertIsNone(error)
        self.assertLess(world.calls.index(("phone now",)),
                        world.calls.index(("his window", dt.SETTINGS, "20e9318", None)))
        marks = [line.strip() for line in out.splitlines() if line.strip().startswith("timeline:")]
        labels = [re.sub(r"^timeline: \+\d+ ms ", "", m) for m in marks]
        self.assertEqual(labels, [
            "his window KWin's active: focused display 54",
            "after the agent's open: focused display 54",
            "after the tap: focused display 54",
            "before the type: focused display 54",
            "right after the type: focused display 54",
            "after the type's restore: focused display 54"])
        # Phone times in ms from the read before his window (the fake clock moves 250 ms a read).
        ms = [int(re.match(r"timeline: \+(\d+) ms", m).group(1)) for m in marks]
        self.assertEqual(ms, sorted(ms))
        self.assertTrue(all(v % 250 == 0 and v > 0 for v in ms), ms)
        # The tap's and the type's marks bracket them.
        calls = [c[:2] if c[0] == "mcp" else c for c in world.calls]
        tap, typ = calls.index(("mcp", "tap")), calls.index(("mcp", "type_text"))
        self.assertEqual(calls[tap + 1:typ], [("phone now",), ("top focused",),
                                              ("top focused",),
                                              ("phone now",), ("top focused",)])
        self.assertEqual(calls[typ + 1:typ + 3], [("phone now",), ("top focused",)])
        # Then the wait for his display (one read: it is his), then the restore's mark.
        self.assertEqual(calls[typ + 3:typ + 6], [("top focused",), ("phone now",),
                                                  ("top focused",)])
        # Minor 4: (a)'s wait reads the focused display before the open's mark reads the clock.
        opened = calls.index(("mcp", "open_app"))
        first_read = calls.index(("top focused",), opened)
        open_mark = calls.index(("phone now",), opened)
        self.assertLess(first_read, open_mark, "the open's mark came before (a)'s wait")

    def test_item_50_fails_when_the_phones_focus_stays_on_the_agents_display(self):
        """(a) failing no longer skips (b) (fix 5 round 1, Minor 1): both are run and reported."""
        world = FakeAgentWorld()
        opened = lambda w: any(c[:2] == ("mcp", "open_app") for c in w.calls)  # noqa: E731
        world.top_reads = lambda w: 61 if opened(w) else w.HIS_DISPLAY
        world, error, out = self.run_item(50, world, wait_until=_fast_wait)
        self.assertIn("(a) the phone's focused display back on his window's (54)", str(error))
        self.assertIn(("mcp", "type_text"), [c[:2] for c in world.calls])
        self.assertIn(f"(b) LanternTest: text={dt.TEXT_50}", out)
        self.assertIn((("his kill",)), world.calls)
        self.assertEqual(world.windows, {})
        self.assertEqual(world.calls[-1], ("test screen", False))
        # Back on his, then moved during the hold: fails too, naming the display.
        world = FakeAgentWorld()
        reads = {"n": 0}

        def moves_later(w):
            if not opened(w):
                return w.HIS_DISPLAY
            reads["n"] += 1
            return w.HIS_DISPLAY if reads["n"] < 3 else 61
        world.top_reads = moves_later
        _, error, _ = self.run_item(50, world, wait_until=_fast_wait)
        self.assertIn("(a) the phone's focused display moved to 61", str(error))

    def test_item_50_reports_a_and_b_when_both_fail(self):
        world = FakeAgentWorld()
        opened = lambda w: any(c[:2] == ("mcp", "open_app") for c in w.calls)  # noqa: E731
        world.top_reads = lambda w: 61 if opened(w) else w.HIS_DISPLAY
        real = world.mcp_call

        def lost(name, args):
            if name != "type_text":
                return real(name, args)
            world.calls.append(("mcp", name, dict(args)))
            return True, {"op": "done", "win": args["window"], "w": 721, "h": 1447}
        world.mcp_call = lost
        world, error, out = self.run_item(50, world, wait_until=_fast_wait)
        self.assertIn("(a) the phone's focused display back on his window's (54)", str(error))
        self.assertIn("(b) the agent's text never reached", str(error))
        self.assertIn("helper: no `ui: type win=7` line since the read before his window", out)
        self.assertIn(("his kill",), world.calls)
        self.assertEqual(world.calls[-1], ("test screen", False))

    def test_item_50_fails_when_the_text_never_arrives_and_prints_the_helpers_type_lines(self):
        """Fix 6: on a (b) failure the helper's whole `ui: type` lines since before his window
        are printed (a window id, an outcome, a time), merged with the focused-display marks, ms
        from the read before his window; never the text, nothing else of the log."""
        world = FakeAgentWorld()
        real = world.mcp_call
        world.logcat += [
            ("LanternCompanion", "ime created display=54", 100.1),
            ("lantern", "ui: attached", 100.2),
        ]

        def lost(name, args):
            if name != "type_text":
                return real(name, args)
            world.calls.append(("mcp", name, dict(args)))
            world.logcat += [
                ("lantern", f"ui: type win={args['window']} not_applied ms=12", 102.5),
                ("lantern", "ui: type win=7 done " + args["text"], 102.6),
                ("lantern", "something else " + args["text"], 102.7),
            ]
            return True, {"op": "done", "win": args["window"], "w": 721, "h": 1447}
        world.mcp_call = lost
        world, error, out = self.run_item(50, world, wait_until=_fast_wait)
        self.assertIn("(b) the agent's text never reached", str(error))
        self.assertIn("helper: +2500 ms ui: type win=7 not_applied ms=12", out)
        lines = [line.strip() for line in out.splitlines()
                 if line.strip().startswith(("helper:", "timeline:"))]
        # After the six marks as they were read, the merged block: six marks and one line.
        block = lines[6:]
        self.assertEqual(len(block), 7, lines)
        at = [int(re.match(r"\w+: \+(\d+) ms", line).group(1)) for line in block]
        self.assertEqual(at, sorted(at))
        self.assertNotIn(dt.TEXT_50, out)
        self.assertNotIn("something else", out)
        self.assertNotIn("ime created", out)
        self.assertNotIn("ui: attached", out)
        self.assertIn(("his kill",), world.calls)
        self.assertEqual(world.calls[-1], ("test screen", False))

    def test_item_50_reads_the_helpers_log_from_before_his_window(self):
        seen = []
        world = FakeAgentWorld()
        real = world.mcp_call

        def lost(name, args):
            if name != "type_text":
                return real(name, args)
            world.calls.append(("mcp", name, dict(args)))
            return True, {"op": "done", "win": args["window"], "w": 721, "h": 1447}
        world.mcp_call = lost

        def logcat(since, tags, serial=None):
            seen.append((since, tuple(tags)))
            return []
        _, error, _ = self.run_item(50, world, wait_until=_fast_wait, logcat_since=logcat)
        self.assertIn("(b)", str(error))
        # The helper's read starts at the clock read before his window (the fake's first: 100.0).
        self.assertIn((100.0, ("lantern",)), seen)

    def test_item_50_refuses_a_settings_window_already_open_and_a_reused_one(self):
        world = FakeAgentWorld()
        world.windows = {3: dt.SETTINGS}
        world, error, _ = self.run_item(50, world)
        self.assertIn("must be a new one", str(error))
        self.assertFalse([c for c in world.calls if c[0] in ("his window", "mcp start")])
        world = FakeAgentWorld()
        world.windows = {4: dt.COMPANION}
        world, error, _ = self.run_item(50, world)
        self.assertIn("reused a window", str(error))
        self.assertEqual(world.windows, {4: dt.COMPANION}, "closed a window it did not open")

    def by_hand_world(self, after_reset="", clicks_after=2):
        """Item 50 with --manual: KWin's focus reset leaves `after_reset` active; his click makes
        his window active after `clicks_after` reads of the active window (None: never)."""
        world = FakeAgentWorld()
        reads = []

        def kwin(js, name):
            world.calls.append(("kwin", name))
            if js is dt.UNFOCUS:
                world.active = after_reset
                reads.clear()
            return [f"active={world.active}"]

        def active_class():
            if any(c == ("kwin", "lantern_unfocus") for c in world.calls):
                reads.append(1)
                if clicks_after is not None and len(reads) > clicks_after:
                    world.active = "lantern." + dt.SETTINGS
            return world.active
        return world, dict(kwin=kwin, active_class=active_class, MANUAL_RUN=True, MANUAL_WAIT=0.5)

    def test_item_50_by_hand_waits_for_his_click_instead_of_activating_his_window(self):
        """Fix 7 round 1: with --manual the suite does not make his window active by script
        (no input, so KWin's last input stays with the window he used before, which may then
        activate itself); it resets KWin's focus to no window, asks for his click on his
        window's title bar and waits until his window is KWin's active one."""
        world, extra = self.by_hand_world()
        world, error, out = self.run_item(50, world, **extra)
        self.assertIsNone(error)
        self.assertNotIn(("activate", dt.SETTINGS), world.calls)
        reset = world.calls.index(("kwin", "lantern_unfocus"))
        first_open = world.calls.index(("mcp", "open_app", {"serial": "20e9318",
                                                            "package": dt.COMPANION}))
        self.assertLess(reset, first_open)
        self.assertLess(world.calls.index(("his window", dt.SETTINGS, "20e9318", None)), reset)
        self.assertIn(">>> Click the title bar of your new Settings window", out)
        self.assertIn("his window is KWin's active one by his click", out)
        self.assertLess(out.index(">>> Click the title bar"), out.index("by his click"))
        self.assertIn(f"(b) LanternTest: text={dt.TEXT_50}", out)

    def test_item_50_automatic_activates_by_script_and_asks_nothing(self):
        world, error, out = self.run_item(50)
        self.assertIsNone(error)
        self.assertIn(("activate", dt.SETTINGS), world.calls)
        self.assertNotIn(">>>", out)

    def test_item_50_by_hand_fails_when_his_window_stays_active_or_he_never_clicks(self):
        # The reset left his window active: no edge his click could make.
        world, extra = self.by_hand_world(after_reset="lantern." + dt.SETTINGS)
        world, error, out = self.run_item(50, world, **extra)
        self.assertIn("still KWin's active one after the focus reset", str(error))
        self.assertNotIn(">>>", out)
        self.assertFalse([c for c in world.calls if c[:2] == ("mcp", "open_app")])
        self.assertEqual(world.windows, {})
        # Another window took the focus after the reset: still waits for his click, passes.
        world, extra = self.by_hand_world(after_reset="org.kde.konsole")
        world, error, _ = self.run_item(50, world, **extra)
        self.assertIsNone(error)
        # He never clicks: fails on the wait, opens no agent window.
        world, extra = self.by_hand_world(clicks_after=None)
        world, error, _ = self.run_item(50, world, **extra)
        self.assertIn("his click", str(error))
        self.assertFalse([c for c in world.calls if c[:2] == ("mcp", "open_app")])
        self.assertIn(("his kill",), world.calls)

    def test_item_50_judges_kwin_and_the_restore_after_the_type(self):
        # The agent's window took KWin's focus.
        world = FakeAgentWorld()
        real = world.mcp_call

        def steals(name, args):
            r = real(name, args)
            if name == "open_app":
                world.active = "lantern." + dt.COMPANION
            return r
        world.mcp_call = steals
        _, error, _ = self.run_item(50, world)
        self.assertIn("took the keyboard focus", str(error))
        # Fix 6 round 1 (Important 1): the type moved the phone's focused display and it never
        # came back to his within 3 s (lanternd's restore after the type): fails.
        world = FakeAgentWorld()
        typed = lambda w: any(c[:2] == ("mcp", "type_text") for c in w.calls)  # noqa: E731
        world.top_reads = lambda w: 61 if typed(w) else w.HIS_DISPLAY
        _, error, _ = self.run_item(50, world, wait_until=_fast_wait)
        self.assertIn("(b) the phone's focused display back on his window's (54) after the type",
                      str(error))
        # Moved for the moment of the type, then handed back: passes (the move is a diagnostic).
        world = FakeAgentWorld()
        after_type = {"n": 0}

        def back_later(w):
            if not typed(w):
                return w.HIS_DISPLAY
            after_type["n"] += 1
            return 61 if after_type["n"] == 1 else w.HIS_DISPLAY
        world.top_reads = back_later
        _, error, out = self.run_item(50, world, wait_until=_fast_wait)
        self.assertIsNone(error)
        self.assertIn("right after the type: focused display 61", out)
        self.assertIn("after the type's restore: focused display 54", out)
        # The tap's restore never came: reported, and the item goes on to the type.
        world = FakeAgentWorld()
        tapped = lambda w: any(c[:2] == ("mcp", "tap") for c in w.calls)  # noqa: E731
        world.top_reads = lambda w: 61 if tapped(w) else w.HIS_DISPLAY
        world, error, _ = self.run_item(50, world, wait_until=_fast_wait)
        self.assertIn("back on his window's (54) after the tap", str(error))
        self.assertIn(("mcp", "type_text"), [c[:2] for c in world.calls])
        # The text came, but not through UI automation (the keyboard committed it).
        world = FakeAgentWorld()
        real3 = world.mcp_call

        def keyboard(name, args):
            r = real3(name, args)
            if name == "type_text":
                world.logcat.append(("LanternCompanion", "ime op=commit ok=true len=16"))
            return r
        world.mcp_call = keyboard
        _, error, _ = self.run_item(50, world)
        self.assertIn("(b) the Lantern keyboard committed 1 time(s)", str(error))
        # A log line holding the text fails.
        world = FakeAgentWorld()
        real2 = world.mcp_call

        def leaks(name, args):
            r = real2(name, args)
            if name == "type_text":
                world.logcat.append(("lantern", "commit " + args["text"]))
            return r
        world.mcp_call = leaks
        _, error, _ = self.run_item(50, world)
        self.assertIn("hold the typed text", str(error))

    def test_item_50_pure_readers(self):
        self.assertEqual(dt.top_focused_of("x\n  mTopFocusedDisplayId=57\n"), 57)
        self.assertIsNone(dt.top_focused_of("nothing"))
        self.assertIsNone(dt.top_focused_of(None))
        # Android 17's `dumpsys input_method` has no token-display field (RESULTS.md, S5): no
        # reader for it.
        self.assertFalse(hasattr(dt, "ime_token_of") or hasattr(dt, "ime_token_display"))
        # The phone's clock in ms; a `date` without %3N falls back (None here).
        self.assertEqual(dt.phone_ms_of("1794057546123\n"), 1794057546.123)
        self.assertIsNone(dt.phone_ms_of("17940575463N"))
        self.assertIsNone(dt.phone_ms_of(""))
        # Fix 6: the keyboard-line readers are gone (agents' typing takes no keyboard).
        for gone in ("IME_LINE", "IMMS_LINE", "IMMS_TAG", "keyboard_line", "ime_lines"):
            self.assertFalse(hasattr(dt, gone), gone)
        lines = [(100.0, "ui: type win=7 done ms=3"),
                 (100.1, "ui: type win=8 done ms=3"),
                 (100.2, "ui: type win=7 not_applied ms=12"),
                 (100.3, "ui: type win=7 no_field"),
                 (100.35, "ui: type win=7 failed (java.lang.IllegalStateException)"),
                 (100.4, "ui: type win=7 done secret"),
                 (100.5, "ui: type win=7 done ms=3 secret"),
                 (100.6, "ime op=commit ok=true len=4"),
                 (100.7, "ime op=commit dropped len=4: typed for display 61, the keyboard is "
                         "on display 54"),
                 (100.8, "ime created display=61"),
                 (99.0, "ui: type win=7 session_ended ms=1")]
        self.assertEqual(dt.ui_type_outcomes(lines, 7),
                         ["done", "not_applied", "no_field",
                          "failed (java.lang.IllegalStateException)", "session_ended"])
        self.assertEqual(dt.keyboard_commits(lines), 2)
        marks = [(100.25, "after the tap: focused display 61")]
        self.assertEqual(dt.timeline_lines(marks, lines, 100, tail=2), [
            "timeline: +250 ms after the tap: focused display 61",
            "helper: +300 ms ui: type win=7 no_field",
            "helper: +350 ms ui: type win=7 failed (java.lang.IllegalStateException)"])

    def test_item_49_flow_and_cleanup(self):
        world, error, _ = self.run_item(49)
        self.assertIsNone(error)
        order = [c for c in world.calls if c[:1] in (("start holder",),)
                 or c[:2] in (("mcp", "read_tree"), ("adb", "shell"))]
        start = order.index(("start holder",))
        self.assertTrue(any(c[:2] == ("mcp", "read_tree") for c in order[start:]))
        self.assertIn(("adb", "shell", "kill", "4242"), world.calls)
        self.assertEqual(dt.HOLDER_PIDS, set())
        # Another uiautomator already running: refused before starting a holder.
        world = FakeAgentWorld()
        world.uia_pids = {77}
        world, error, _ = self.run_item(49, world)
        self.assertIn("already running", str(error))
        self.assertNotIn(("start holder",), world.calls)
        self.assertNotIn(("adb", "shell", "kill", "77"), world.calls, "killed another tool")
        # A holder that crashes at start ends the wait at once.
        world = FakeAgentWorld()
        t0 = time.monotonic()

        def crashing():
            world.calls.append(("start holder",))
            child = types.SimpleNamespace(poll=lambda: 1, terminate=lambda: None,
                                          wait=lambda t=None: 1)
            dt.HOLDERS.append(child)
            return child, 4242
        world, error, _ = self.run_item(49, world, start_holder=crashing)
        self.assertIn("exited at start", str(error))
        self.assertLess(time.monotonic() - t0, 5)
        # A failure after the holder started still kills it (by its pid).
        world = FakeAgentWorld()
        real = world.mcp_call

        def no_refusal(name, args):
            if name == "read_tree" and world.holder_running:
                return True, {"elements": []}
            return real(name, args)
        world.mcp_call = no_refusal
        world, error, _ = self.run_item(49, world)
        self.assertIn("it worked", str(error))
        self.assertIn(("adb", "shell", "kill", "4242"), world.calls)
        self.assertEqual(world.windows, {})

    def test_items_after_47_wait_for_the_pause_its_input_caused(self):
        """Acceptance fix 1 (defect B): item 47 failed early (its read_tree refused while he
        scrolled) and item 49's open_app came 0.1 s later, inside lanternd's pause after his
        last step: refused user_active. Items 48 and 49 now wait until HIS_QUIET s after the
        last synthetic step of an earlier item before their first agent call."""
        acts = {"open_app", "tap", "type_text", "press_key", "swipe", "scroll"}
        pause = 0.5  # lanternd's pause after his last step, scaled (HIS_QUIET is 0.6 here)
        for n in (48, 49):
            world = FakeAgentWorld()
            real = world.mcp_call
            refused = []

            def lanternd(name, args, world=world, real=real, refused=refused):
                his = world.his
                if name == "read_tree" and his is not None and not world.his_killed:
                    # Run 1: no window on a fresh attach while he scrolls: item 47 fails early.
                    return False, {"error": "no_content", "message": "no window on this display yet"}
                if his is not None and name in acts and time.time() < his.t0 + 0.15 + pause:
                    refused.append(name)
                    return False, {"error": "user_active", "message": "his input", "retry_ms": 100}
                return real(name, args)
            world.mcp_call = lanternd
            world.his_killed = False
            out = io.StringIO()
            with world.patches(), contextlib.redirect_stdout(out):
                real_his = dt.Window

                def his_window(*a, **k):
                    w = real_his(*a, **k)
                    w.kill = lambda: setattr(world, "his_killed", True)
                    return w
                dt.Window = his_window
                with self.assertRaises(dt.Fail) as e47:
                    dt.Suite.__new__(dt.Suite).his_input_pauses_the_agent()
                self.assertIn("read_tree during his input", str(e47.exception))
                self.assertTrue(world.his_killed)
                self.assertIsNotNone(dt.LAST_SYNTHETIC_STEP, "item 47 records his last step")
                refused.clear()
                getattr(dt.Suite.__new__(dt.Suite), AGENT_ITEMS[n])()
            self.assertEqual(refused, [], f"item {n} acted inside the pause after item 47")

    def test_wait_after_synthetic_steps_sleeps_only_after_a_step(self):
        sleeps = []
        with patched(dt, HIS_QUIET=4.0, LAST_SYNTHETIC_STEP=None), \
                mock.patch.object(dt.time, "sleep", sleeps.append), \
                contextlib.redirect_stdout(io.StringIO()):
            dt.wait_after_synthetic_steps()
            self.assertEqual(sleeps, [], "no earlier step: no sleep")
            dt.LAST_SYNTHETIC_STEP = time.time() - 1.0
            dt.wait_after_synthetic_steps()
            self.assertEqual(len(sleeps), 1)
            self.assertTrue(2.5 < sleeps[0] <= 3.0, sleeps)
            dt.LAST_SYNTHETIC_STEP = time.time() - 10.0
            dt.wait_after_synthetic_steps()
            self.assertEqual(len(sleeps), 1, "long past: no sleep")
        # Item 47 records the last step its window sent, also when it failed early; a window
        # whose log can't be read counts as a step now (the kill time bounds the last one).
        with patched(dt, LAST_SYNTHETIC_STEP=None, debug_steps_sent=lambda w: [5.0, 7.0]):
            dt.note_synthetic_steps(object())
            self.assertEqual(dt.LAST_SYNTHETIC_STEP, 7.0)

        def unreadable(w):
            raise OSError("gone")
        with patched(dt, LAST_SYNTHETIC_STEP=None, debug_steps_sent=unreadable):
            before = time.time()
            dt.note_synthetic_steps(object())
            self.assertGreaterEqual(dt.LAST_SYNTHETIC_STEP, before)
        with patched(dt, LAST_SYNTHETIC_STEP=None, debug_steps_sent=lambda w: []):
            dt.note_synthetic_steps(object())
            self.assertIsNone(dt.LAST_SYNTHETIC_STEP, "no step sent: no wait owed")

    def test_cleanup_steps_are_each_guarded(self):
        """A failing window close does not skip stopping lantern mcp or the test screen."""
        world = FakeAgentWorld()
        world.refuse["close_window"] = {"error": "not_connected", "message": "gone"}
        world.refuse["type_text"] = {"error": "busy", "message": "m"}
        world, error, out = self.run_item(46, world)
        self.assertIn("busy", str(error))
        self.assertIn(f"cleanup failed: close new {dt.COMPANION} windows", out)
        self.assertIn(("mcp close",), world.calls)
        self.assertEqual(world.calls[-1], ("test screen", False))

    def test_final_cleanup_stops_agent_windows_and_holders(self):
        procs = {50: ["/x/lantern", "open", "--phone", "20e9318", "--", dt.SETTINGS],
                 51: ["/x/lantern", "open", "--phone", "20e9318", "--", dt.SETTINGS]}
        killed = []
        with patched(dt, AGENT_PIDS={50: procs[50], 52: ["gone"]}, proc_cmdlines=lambda: procs), \
                mock.patch.object(dt.os, "kill", lambda pid, sig: killed.append(pid)), \
                contextlib.redirect_stdout(io.StringIO()):
            dt.stop_agent_windows()
        self.assertEqual(killed, [50], "only the agent's own still-running window is stopped")
        # Holders: only the pids their own shells printed are killed (9 is another tool's); a pid
        # pidof no longer lists is forgotten; every local child is terminated and reaped.
        kills, running = [], {4242, 9}
        child = FakeChild()

        def kill(pid, serial=None):
            kills.append(pid)
            running.discard(pid)
        owed, children = {4242, 4243}, [child]
        with patched(dt, HOLDER_PIDS=owed, HOLDERS=children,
                     uiautomator_pids=lambda serial=None: set(running), kill_phone_pid=kill), \
                contextlib.redirect_stdout(io.StringIO()):
            dt.stop_holders()
        self.assertEqual(kills, [4242], "a uiautomator the suite did not start was killed")
        self.assertEqual(owed, set())
        self.assertEqual(children, [])
        self.assertTrue(child.reaped)


class HolderFix1Tests(unittest.TestCase):
    """Fix round 1, group 1 (S1, J1): item 49 kills only the pid its holder's own shell printed,
    an unreadable pidof is never "none", and the local `adb shell` child is always ended."""

    def run49(self, world, **extra):
        owed, children = set(), []
        out = io.StringIO()
        with world.patches(HOLDER_PIDS=owed, HOLDERS=children, **extra), \
                contextlib.redirect_stdout(out):
            try:
                dt.Suite.__new__(dt.Suite).ui_automation_in_use_by_another_tool()
                error = None
            except dt.Fail as e:
                error = e
        return error, owed, children, out.getvalue()

    def test_a_foreign_uiautomator_is_never_killed(self):
        world = FakeAgentWorld()
        world.foreign_after_start = {77}  # appears after the "none running" check
        error, owed, children, _ = self.run49(world)
        self.assertIsNone(error)
        kills = [c for c in world.calls if c[:3] == ("adb", "shell", "kill")]
        self.assertEqual(kills, [("adb", "shell", "kill", "4242")])
        self.assertIn(77, world.uia_pids, "another tool's uiautomator was killed")
        self.assertEqual((owed, children), (set(), []))
        self.assertTrue(all(h.poll() is not None for h in world.holders))

    def test_an_unreadable_pidof_keeps_the_holder_owed(self):
        world = FakeAgentWorld()
        reads = {"n": 0}

        def pidof(serial=None):
            if world.unreadable:
                raise dt.Fail("cannot tell which uiautomator runs (adb pidof exit 255)")
            return set(world.uia_pids)
        world.unreadable = False
        real = world.mcp_call

        def tree(name, args):
            r = real(name, args)
            if name == "read_tree" and not r[0]:
                world.unreadable = True  # adb goes away after the refusal
            return r
        world.mcp_call = tree
        error, owed, children, out = self.run49(world, uiautomator_pids=pidof)
        self.assertIn("cannot tell", str(error))
        self.assertEqual(owed, {4242}, "an unreadable pidof forgot the holder")
        self.assertEqual(children, [], "the local adb child was not ended")
        self.assertIn(("holder reaped",), world.calls)
        del reads

    def test_a_raising_kill_still_ends_the_local_child(self):
        world = FakeAgentWorld()

        def kill(pid, serial=None):
            world.calls.append(("kill", pid))
            raise dt.Fail("adb -s 20e9318 shell kill 4242 -> 1: error: closed")
        error, owed, children, _ = self.run49(world, kill_phone_pid=kill)
        self.assertIn("closed", str(error))
        self.assertEqual(owed, {4242})
        self.assertEqual(children, [])
        self.assertIn(("holder reaped",), world.calls)

    def test_the_local_child_is_ended_on_every_path(self):
        # Pass; fail after the start (read_tree not refused); a holder that dies at start.
        world = FakeAgentWorld()
        error, owed, children, _ = self.run49(world)
        self.assertIsNone(error)
        self.assertEqual(children, [])
        self.assertTrue(world.holders and all(h.poll() is not None for h in world.holders))
        world = FakeAgentWorld()
        real = world.mcp_call
        world.mcp_call = lambda n, a: ((True, {"elements": []})
                                       if n == "read_tree" and world.holder_running
                                       else real(n, a))
        error, owed, children, _ = self.run49(world)
        self.assertIn("it worked", str(error))
        self.assertEqual((owed, children), (set(), []))
        self.assertTrue(world.holders and all(h.poll() is not None for h in world.holders))
        world = FakeAgentWorld()
        child = FakeChild()
        child.poll = lambda: 1 if not child.reaped else 0

        def dying():
            dt.HOLDERS.append(child)
            dt.HOLDER_PIDS.add(4242)
            return child, 4242
        error, owed, children, _ = self.run49(world, start_holder=dying)
        self.assertIn("exited at start", str(error))
        self.assertEqual(children, [])
        self.assertEqual(owed, set())  # pidof never listed it: nothing to kill

    def test_stop_holders_keeps_an_unreadable_pid_and_ends_the_child(self):
        child = FakeChild()
        owed, children = {4242}, [child]

        def pidof(serial=None):
            raise dt.Fail("cannot tell which uiautomator runs (adb pidof exit 255)")
        with patched(dt, HOLDER_PIDS=owed, HOLDERS=children, uiautomator_pids=pidof,
                     kill_phone_pid=lambda *a, **k: self.fail("killed without a read")), \
                contextlib.redirect_stdout(io.StringIO()), self.assertRaises(dt.Fail):
            dt.stop_holders()
        self.assertEqual(owed, {4242})
        self.assertEqual(children, [])
        self.assertEqual(child.signals, ["TERM"])

    def test_a_pid_still_listed_after_the_kill_stays_owed(self):
        child = FakeChild()
        owed, children = {4242}, [child]
        with patched(dt, HOLDER_PIDS=owed, HOLDERS=children,
                     uiautomator_pids=lambda serial=None: {4242},
                     kill_phone_pid=lambda pid, serial=None: None, wait_until=_fast_wait), \
                contextlib.redirect_stdout(io.StringIO()), self.assertRaises(dt.Fail):
            dt.stop_holders()
        self.assertEqual(owed, {4242}, "a holder pidof still lists was forgotten")
        self.assertEqual(children, [])

    def test_uiautomator_pids_is_tri_state(self):
        def run(rc, out="", err="", exc=None):
            def fake(args, **kw):
                self.assertEqual(args[-3:], ["shell", "pidof", "uiautomator"])
                if exc:
                    raise exc
                return types.SimpleNamespace(returncode=rc, stdout=out, stderr=err)
            proxy = types.SimpleNamespace(**{k: getattr(subprocess, k) for k in
                                             ("TimeoutExpired", "PIPE", "DEVNULL")}, run=fake)
            with patched(dt, subprocess=proxy):
                return dt.uiautomator_pids()
        self.assertEqual(run(0, "123 456\n"), {123, 456})
        self.assertEqual(run(1), set())
        for case in (dict(rc=255, err="error: no devices/emulators found"),
                     dict(rc=1, err="adb: error"), dict(rc=0, out="pidof: bad\n"),
                     dict(rc=0), dict(rc=0, exc=subprocess.TimeoutExpired("adb", 20)),
                     dict(rc=0, exc=FileNotFoundError("adb"))):
            with self.assertRaises(dt.Fail) as cm:
                run(**case)
            self.assertIn("cannot tell", str(cm.exception))

    def test_start_holder_takes_the_pid_its_shell_printed(self):
        r, w = os.pipe()
        os.write(w, b"4242\n")
        stdout = os.fdopen(r, "r")
        seen = []

        def popen(args, **kw):
            seen.append(args)
            return types.SimpleNamespace(stdout=stdout, poll=lambda: None)
        proxy = types.SimpleNamespace(**{k: getattr(subprocess, k) for k in
                                         ("TimeoutExpired", "PIPE", "DEVNULL")}, Popen=popen)
        owed, children = set(), []
        try:
            with patched(dt, subprocess=proxy, HOLDER_PIDS=owed, HOLDERS=children,
                         SERIAL="20e9318"):
                child, pid = dt.start_holder()
        finally:
            os.close(w)
            stdout.close()
        self.assertEqual(seen, [["adb", "-s", "20e9318", "shell", dt.HOLDER_SHELL]])
        self.assertEqual((pid, owed, children), (4242, {4242}, [child]))
        # No pid printed: refused, the child is still owed (the cleanup ends it).
        r, w = os.pipe()
        os.close(w)
        stdout = os.fdopen(r, "r")
        owed, children = set(), []
        try:
            with patched(dt, subprocess=proxy, HOLDER_PIDS=owed, HOLDERS=children,
                         HOLDER_START_WAIT=0.2), self.assertRaises(dt.Fail):
                dt.start_holder()
        finally:
            stdout.close()
        self.assertEqual((owed, len(children)), (set(), 1))

    def test_a_pid_already_gone_is_not_an_error(self):
        def adb(*args, **kw):
            raise dt.Fail("adb -s x shell kill 4242 -> 1: /system/bin/sh: kill: 4242: No such process")
        with patched(dt, adb=adb):
            dt.kill_phone_pid(4242)

        def adb2(*args, **kw):
            raise dt.Fail("adb -s x shell kill 4242 -> 1: error: closed")
        with patched(dt, adb=adb2), self.assertRaises(dt.Fail):
            dt.kill_phone_pid(4242)


class LeftoverFix1Tests(unittest.TestCase):
    """Fix round 1, group 2 (S3, S4, S6, S7; J2): the dump file and agent-opened windows have a
    final backstop that also works for a lost open_app answer and a killed run; 44, 45, 49
    refuse an open Settings window; 47 lets his first step settle; 44 needs "dumped to"."""

    def run_item(self, n, world, **extra):
        out = io.StringIO()
        with world.patches(**extra), contextlib.redirect_stdout(out):
            try:
                getattr(dt.Suite.__new__(dt.Suite), AGENT_ITEMS[n])()
                return None, out.getvalue()
            except dt.Fail as e:
                return e, out.getvalue()

    def owed(self, world):
        with patched(dt, suite_state_file=lambda: world.state_path):
            owed = dt.read_agent_owed()
        return {"dumps": owed["dumps"], "windows": owed["windows"]}

    def heal(self, world, **extra):
        out = io.StringIO()
        with world.patches(**extra), contextlib.redirect_stdout(out):
            warnings = dt.heal_agent_leftovers()
        return warnings, out.getvalue()

    def test_the_dump_is_owed_before_it_is_made_and_healed_by_the_final_cleanup(self):
        world = FakeAgentWorld()
        seen = {}
        real = world.adb

        def adb(*args, **kw):
            if args[:2] == ("shell", "uiautomator"):
                seen["owed"] = self.owed(world)["dumps"]
            if args[:2] == ("shell", "rm"):
                raise dt.Fail("adb: error: closed")  # the item's own delete fails
            return real(*args, **kw)
        error, out = self.run_item(44, world, adb=adb)
        self.assertEqual(seen["owed"], ["20e9318"], "the dump was made before it was owed")
        self.assertIsNotNone(error)  # the cleanup step failed after a pass: reported
        self.assertEqual(self.owed(world)["dumps"], ["20e9318"])
        warnings, out = self.heal(world)
        self.assertEqual(warnings, [])
        self.assertIn(("adb", "shell", "rm", "-f", dt.UI_DUMP_44), world.calls)
        self.assertEqual(self.owed(world)["dumps"], [])
        # A clean run owes nothing afterwards.
        world = FakeAgentWorld()
        self.assertIsNone(self.run_item(44, world)[0])
        self.assertEqual(self.owed(world), {"dumps": [], "windows": []})

    def test_final_cleanup_runs_the_backstop_whatever_the_items(self):
        final, _ = _method_source("final_cleanup")
        self.assertIn("heal_agent_leftovers()", final)
        heal, _ = _method_source("heal_agent_leftovers")
        self.assertIn("delete_dump(serial)", heal)
        delete, _ = _method_source("delete_dump")
        self.assertIn('"rm", "-f", UI_DUMP_44', delete)

    def test_a_window_whose_open_answer_was_lost_is_closed(self):
        world = FakeAgentWorld()
        real = world.mcp_call

        def lost(name, args):
            r = real(name, args)
            if name == "open_app":
                raise dt.Fail("lantern mcp: no answer to tools/call within 40 s")
            return r
        world.mcp_call = lost
        error, _ = self.run_item(45, world)
        self.assertIn("no answer", str(error))
        self.assertEqual(world.windows, {}, "the window whose answer was lost stayed open")
        self.assertEqual(self.owed(world)["windows"], [])

    def test_his_window_in_the_before_set_is_never_closed(self):
        world = FakeAgentWorld()
        world.windows = {3: dt.COMPANION}  # his companion window: open_app reuses it
        error, _ = self.run_item(46, world)
        self.assertIsNone(error)
        self.assertEqual(world.windows, {3: dt.COMPANION})
        self.assertNotIn(("mcp", "close_window", {"window": 3}), world.calls)

    def record(self, world, ids, lanternd=1000, pkg=None, **extra):
        rec = dict({"key": "k1", "item": "45", "serial": "20e9318", "pkg": pkg or dt.SETTINGS,
                    "lanternd": lanternd, "ids": ids}, **extra)
        with patched(dt, suite_state_file=lambda: world.state_path):
            dt.update_agent_owed(lambda o: o["windows"].append(rec))
        return rec

    def test_a_killed_runs_windows_are_closed_by_the_next_run(self):
        # Exact ids only: 9 was recorded; 3 and 10 (his) are never closed.
        world = FakeAgentWorld()
        world.windows = {3: dt.SETTINGS, 9: dt.SETTINGS, 10: dt.SETTINGS}
        self.record(world, [9])
        warnings, _ = self.heal(world)
        self.assertEqual(warnings, [])
        self.assertEqual(world.windows, {3: dt.SETTINGS, 10: dt.SETTINGS})
        self.assertIn(("mcp close",), world.calls)
        self.assertEqual(self.owed(world)["windows"], [])
        # After a lanternd restart its windows are gone (ids restart): nothing is closed.
        world = FakeAgentWorld()
        world.windows = {9: dt.SETTINGS}
        self.record(world, [9], lanternd=999)
        warnings, _ = self.heal(world)
        self.assertEqual(world.windows, {9: dt.SETTINGS})
        self.assertFalse([c for c in world.calls if c[0] == "mcp start"])
        self.assertEqual(self.owed(world)["windows"], [])
        # A close that fails keeps the record owed and is reported.
        world = FakeAgentWorld()
        world.windows = {9: dt.SETTINGS}
        world.refuse["close_window"] = {"error": "not_connected", "message": "gone"}
        self.record(world, [9])
        warnings, _ = self.heal(world)
        self.assertEqual(len(warnings), 1)
        self.assertEqual([r["ids"] for r in self.owed(world)["windows"]], [[9]])

    def test_each_close_is_guarded_on_its_own(self):
        world = FakeAgentWorld()
        world.windows = {8: dt.SETTINGS, 9: dt.SETTINGS}
        real = world.mcp_call

        def first_fails(name, args):
            if name == "close_window" and args["window"] == 8:
                return False, {"error": "busy", "message": "m"}
            return real(name, args)
        world.mcp_call = first_fails
        self.record(world, [8, 9])
        warnings, _ = self.heal(world)
        self.assertEqual(world.windows, {8: dt.SETTINGS})
        self.assertIn("window 8", warnings[0])
        self.assertEqual([r["ids"] for r in self.owed(world)["windows"]], [[8]])

    def test_a_corrupt_state_file_is_never_overwritten(self):
        world = FakeAgentWorld()
        world.state_path.write_text("{corrupt")
        with patched(dt, suite_state_file=lambda: world.state_path), \
                self.assertRaises(dt.Fail):
            dt.update_agent_owed(lambda o: o["dumps"].append("x"))
        self.assertEqual(world.state_path.read_text(), "{corrupt")

    def test_44_45_49_refuse_an_open_settings_window(self):
        for n in (44, 45, 49):
            world = FakeAgentWorld()
            world.windows = {3: dt.SETTINGS}
            error, _ = self.run_item(n, world)
            self.assertIn("Settings already has a Lantern window", str(error), n)
            self.assertFalse([c for c in world.calls if c[0] in ("mcp start", "start holder")
                              or c[:2] == ("adb", "shell")], n)

    def test_47_lets_his_first_step_settle_before_the_tap(self):
        world = FakeAgentWorld()
        real = world.mcp_call
        at = {}

        def timed(name, args):
            if name == "tap" and "first" not in at:
                at["first"] = time.time() - world.his.t0
            return real(name, args)
        world.mcp_call = timed
        error, _ = self.run_item(47, world, HIS_SETTLE=0.25,
                                 debug_steps_sent=lambda w: [w.t0 + 0.05 * i for i in range(4)])
        self.assertIsNone(error)
        self.assertGreaterEqual(at["first"], 0.25, "the tap did not wait for his step to settle")
        self.assertEqual(dt.HIS_SETTLE, 0.5)

    def test_44_needs_the_dumped_to_line(self):
        world = FakeAgentWorld()
        world.dump_out = "ERROR: could not get idle state.\n"
        error, out = self.run_item(44, world)
        self.assertIn("without saying it dumped", str(error))
        self.assertNotIn("idle state", str(error) + out)


FAKE_SILENT_MCP = r'''#!/usr/bin/env python3
import signal, sys, time
signal.signal(signal.SIGTERM, signal.SIG_IGN)
for line in sys.stdin:
    pass  # never answers
while True:  # and ignores the end of its stdin
    time.sleep(1)
'''

FAKE_EARLY_MCP = r'''#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    if msg["method"] == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {}}), flush=True)
        continue
    # The answer to the NEXT request comes first, then this one's.
    nxt = {"content": [{"type": "text", "text": json.dumps({"op": "early"})}], "isError": False}
    now = {"content": [{"type": "text", "text": json.dumps({"op": "now"})}], "isError": False}
    if msg["id"] % 2 == 0:
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"] + 1, "result": nxt}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": now}), flush=True)
'''


class JudgeFix1Tests(unittest.TestCase):
    """Fix round 1, group 3 (S2, S5, S8; J3): every check the plan names for items 44-49 fails a
    self-test when it is removed (the reviewer's 16 breaks); 44 and 49 can't judge with an
    accessibility service on; McpClient's limit and kill."""

    def run_item(self, n, world=None, **extra):
        world = world or FakeAgentWorld()
        out = io.StringIO()
        with world.patches(**extra), contextlib.redirect_stdout(out):
            try:
                getattr(dt.Suite.__new__(dt.Suite), AGENT_ITEMS[n])()
                return world, None
            except dt.Fail as e:
                return world, e

    def fake_lantern(self, script):
        d = Path(tempfile.mkdtemp(dir=SCRATCH))
        (d / "bin").mkdir()
        fake = d / "bin" / "lantern"
        fake.write_text(script.replace("/usr/bin/env python3", PYTHON))
        fake.chmod(0o755)
        return d, str(fake)

    # -- S5
    def test_44_and_49_cannot_judge_with_an_accessibility_service_on(self):
        self.assertTrue(issubclass(dt.CannotJudge, dt.Fail))
        for n in (44, 49):
            world = FakeAgentWorld()
            world.a11y = "1"
            world, error = self.run_item(n, world)
            self.assertIsInstance(error, dt.CannotJudge, n)
            self.assertIn("accessibility service is on", str(error))
            self.assertFalse([c for c in world.calls if c[0] in ("mcp start", "start holder")], n)
        main, _ = _method_source("main")
        run, _ = _method_source("run_item")  # Task 6 (window audio): main runs items through it
        self.assertIn("except CannotJudge", run)
        self.assertIn("run_item(", main)
        self.assertIn('"SKIP" if ok is None', main)

    # -- S8
    def test_mcp_client_limit_fires_and_the_child_is_killed_and_reaped(self):
        d, fake = self.fake_lantern(FAKE_SILENT_MCP)
        with patched(dt, subprocess=subprocess, LANTERN=fake, LOG_DIR=d, MCP_CALL_WAIT=0.5,
                     MCP_CLOSE_WAIT=0.3):
            mcp = dt.McpClient("silent")
            t0 = time.monotonic()
            with self.assertRaises(dt.Fail) as cm:
                mcp.start()
            self.assertIn("no answer to initialize", str(cm.exception))
            self.assertLess(time.monotonic() - t0, 5)
            mcp.close()
        self.assertEqual(mcp.p.returncode, -9, "not killed")
        self.assertFalse(Path(f"/proc/{mcp.p.pid}").exists(), "not reaped")

    def test_mcp_client_takes_an_answer_that_came_early(self):
        d, fake = self.fake_lantern(FAKE_EARLY_MCP)
        with patched(dt, subprocess=subprocess, LANTERN=fake, LOG_DIR=d, MCP_CALL_WAIT=5):
            with dt.McpClient("early") as mcp:
                self.assertEqual(mcp.call("list_phones")[1], {"op": "now"})   # id 2
                self.assertEqual(mcp.call("list_phones")[1], {"op": "early"})  # id 3, parked

    # -- S2: the reviewer's breaks
    def test_49_waits_for_the_release_before_the_holder(self):
        world = FakeAgentWorld()
        world.attached_until = time.monotonic() + 0.3  # an earlier item's read still attached
        real_start = world.patches

        def start_holder():
            # S9: a holder started while Lantern's connection is attached crashes at start.
            crashed = (time.monotonic() < world.attached_until
                       or time.monotonic() - dt.LAST_TREE_READ < 0.2)
            child = FakeChild()
            if crashed:
                child.poll = lambda: 1
            else:
                world.holder_running = True
                world.uia_pids = {4242}
            world.holders.append(child)
            dt.HOLDERS.append(child)
            dt.HOLDER_PIDS.add(4242)
            return child, 4242
        world, error = self.run_item(49, world, start_holder=start_holder,
                                     LAST_TREE_READ=time.monotonic(), UI_RELEASED_AFTER=0.2,
                                     A11Y_ORIGINAL="0")
        self.assertIsNone(error)
        del real_start

    # -- final fix item 7 (F2)
    def test_44_to_49_fail_when_a_rotation_key_differs_at_the_end(self):
        """Every agent item reads accelerometer_rotation and user_rotation before Lantern
        attaches and fails, naming the key and both values, if one differs at the end."""
        for n in AGENT_ITEMS:
            for key, was, now in (("user_rotation", "0", "3"),
                                  ("accelerometer_rotation", "1", "0")):
                world = FakeAgentWorld()
                real = world.mcp_call

                def turned(name, args, real=real, world=world, key=key, now=now):
                    if name not in ("open_app", "list_windows"):  # an action, after `before`
                        world.rotation[key] = now  # the item's detach wrote another value
                    return real(name, args)
                world.mcp_call = turned
                world, error = self.run_item(n, world)
                self.assertIsInstance(error, dt.Fail, f"item {n} {key}")
                self.assertNotIsInstance(error, dt.CannotJudge, n)
                self.assertIn(f"{key} {was!r} -> {now!r}", str(error), n)

    def test_44_to_49_take_before_from_before_lantern_attached(self):
        """An earlier item's read is still attached when the item starts (accessibility_enabled
        reads 1, and he changed auto-rotate meanwhile: the detach puts the old value back). The
        item's `before` is the run's original accessibility_enabled and the rotation keys read
        after that release, so the item passes; a `before` taken while attached would fail."""
        for n in AGENT_ITEMS:
            world = FakeAgentWorld()
            world.attached_until = time.monotonic() + 0.3
            world.rotation_attached = {"accelerometer_rotation": "0"}
            world, error = self.run_item(n, world, LAST_TREE_READ=time.monotonic(),
                                         UI_RELEASED_AFTER=0.35, A11Y_ORIGINAL="0")
            self.assertIsNone(error, f"item {n}: {error}")

    def test_settings_check_never_passes_vacuously(self):
        """A match is confirmed by a second read (Android restores the rotation keys just after
        it turns accessibility_enabled off), and a `before` without every key is refused."""
        before = {"accessibility_enabled": "0", "accelerometer_rotation": "1",
                  "user_rotation": "0"}
        reads = [dict(before)] + [dict(before, user_rotation="3")] * 50
        with patched(dt, kept_settings=lambda serial=None: reads.pop(0), LAST_TREE_READ=None,
                     KEPT_WAIT=0.2, KEPT_CONFIRM=0.01), contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaises(dt.Fail) as caught:
                dt.check_settings_kept(before)
        self.assertIn("user_rotation '0' -> '3'", str(caught.exception))
        for bad in ({}, {"accessibility_enabled": "0"}, dict(before, user_rotation="")):
            with patched(dt, kept_settings=lambda serial=None: dict(bad), LAST_TREE_READ=None,
                         KEPT_WAIT=0.2, KEPT_CONFIRM=0.01), \
                    contextlib.redirect_stdout(io.StringIO()):
                with self.assertRaises(dt.Fail) as caught:
                    dt.check_settings_kept(bad)
            self.assertIn("can't judge the phone settings", str(caught.exception))

    def test_46_47_recheck_the_test_screen_after_open_app(self):
        for n in (46, 47):
            world = FakeAgentWorld()
            listed = {"v": True}
            real = world.mcp_call

            def reset(name, args, real=real, listed=listed):
                if name == "open_app":
                    listed["v"] = False  # a new companion link reset it
                return real(name, args)
            world.mcp_call = reset
            world, error = self.run_item(n, world, test_activity_listed=lambda serial=None:
                                         listed["v"])
            self.assertIn("disabled again", str(error), n)

    def test_the_test_screen_waits_for_the_companion_ready(self):
        for n in (46, 47):
            world = FakeAgentWorld()
            polls = {"n": 0}
            base = world.patches().attrs["status"]

            def status():
                polls["n"] += 1
                st = base()
                if polls["n"] <= 3:
                    st["companion"] = "starting"
                return st
            enabled_at = []

            def test_activity(on, serial=None):
                world.calls.append(("test screen", on))
                if on:
                    enabled_at.append(polls["n"])
            world, error = self.run_item(n, world, status=status, test_activity=test_activity)
            self.assertIsNone(error, n)
            self.assertTrue(enabled_at and enabled_at[0] > 3,
                            f"item {n} enabled the test screen before the companion was ready")

    def test_agent_open_records_the_window_process(self):
        world = FakeAgentWorld()
        argv = ["/x/lantern", "open", "--phone", "20e9318", "--", dt.SETTINGS]
        opened = {"v": False}
        real = world.mcp_call

        def mark(name, args):
            if name == "open_app":
                opened["v"] = True
            return real(name, args)
        world.mcp_call = mark
        pids = {}
        with world.patches(AGENT_PIDS=pids,
                           proc_cmdlines=lambda: {77: argv} if opened["v"] else {}), \
                contextlib.redirect_stdout(io.StringIO()):
            dt.agent_open(types.SimpleNamespace(call=lambda n, **a: world.mcp_call(n, a)),
                          dt.SETTINGS, [])
        self.assertEqual(pids, {77: argv})

    def test_44_judges_its_timing_dump_and_detach(self):
        _, error = self.run_item(44, A11Y_DURING=-1)
        self.assertIn("can't judge", str(error))
        world = FakeAgentWorld()
        real = world.adb

        def adb(*args, **kw):
            if args[:2] == ("shell", "uiautomator"):
                raise dt.Fail("adb -s 20e9318 shell uiautomator dump -> 1: ")
            return real(*args, **kw)
        _, error = self.run_item(44, world, adb=adb)
        self.assertIn("uiautomator dump", str(error))
        world = FakeAgentWorld()
        real_call = world.mcp_call

        def no_detach(name, args):
            r = real_call(name, args)
            world.logcat = [x for x in world.logcat if x[1] != "ui: detached"]
            return r
        world.mcp_call = no_detach
        _, error = self.run_item(44, world)
        self.assertIn("ui: detached", str(error))

    def test_45_judges_the_screenshot_and_the_way_back(self):
        world = FakeAgentWorld()
        real = world.mcp_call

        def shot(width=720, png_w=720):
            def call(name, args):
                ok, body = real(name, args)
                if name == "screenshot":
                    import base64
                    body = dict(body, width=width, png=base64.b64encode(
                        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR" + png_w.to_bytes(4, "big")
                        + (1440).to_bytes(4, "big") + b"x" * 30).decode())
                return ok, body
            return call
        world.mcp_call = shot(width=704)
        _, error = self.run_item(45, world)
        self.assertIn("screenshot size", str(error))
        world = FakeAgentWorld()
        real = world.mcp_call
        world.mcp_call = shot(png_w=360)
        _, error = self.run_item(45, world)
        self.assertIn("PNG", str(error))
        world = FakeAgentWorld()
        real = world.mcp_call

        def stuck(name, args):
            r = real(name, args)
            if name == "press_key":
                world.page = "sub"  # back went nowhere
            return r
        world.mcp_call = stuck
        _, error = self.run_item(45, world, wait_until=_fast_wait)
        self.assertIn("the top page again", str(error))

    def test_47_needs_read_tree_during_the_pause(self):
        world = FakeAgentWorld()
        real = world.mcp_call

        def refused(name, args):
            if name == "read_tree" and time.monotonic() < world.paused_until:
                return False, {"error": "user_active", "message": "his input"}
            return real(name, args)
        world.mcp_call = refused
        _, error = self.run_item(47, world)
        self.assertIn("read_tree during his input", str(error))

    def test_48_refuses_a_reused_window(self):
        world = FakeAgentWorld()
        real = world.mcp_call

        def reused(name, args):
            ok, body = real(name, args)
            if name == "open_app":
                body = dict(body, reused=True)
            return ok, body
        world.mcp_call = reused
        _, error = self.run_item(48, world)
        self.assertIn("reused", str(error))

    def test_49_judges_the_holder_and_the_read_after_it(self):
        world = FakeAgentWorld()
        real = world.mcp_call

        def kills_holder(name, args):
            r = real(name, args)
            if name == "read_tree" and not r[0]:
                world.uia_pids.discard(4242)  # the holder died on Lantern's read
                world.holder_running = False
            return r
        world.mcp_call = kills_holder
        _, error = self.run_item(49, world)
        self.assertIn("stopped", str(error))
        world = FakeAgentWorld()
        real = world.mcp_call

        def still_refused(name, args):
            if name == "read_tree" and any(c[:2] == ("adb", "shell") and c[2:3] == ("kill",)
                                           for c in world.calls):
                return False, {"error": "ui_in_use", "message": "in use by another tool"}
            return real(name, args)
        world.mcp_call = still_refused
        _, error = self.run_item(49, world, wait_until=_fast_wait)
        self.assertIn("read_tree works again", str(error))


def _fast_wait(what, timeout, fn, interval=0.1):
    """dt.wait_until with its limits cut to 0.3 s (the fakes never change their mind later)."""
    return _REAL_WAIT_UNTIL(what, min(timeout, 0.3), fn, interval=0.01)


_REAL_WAIT_UNTIL = dt.wait_until
_REAL_LANTERND_SEAMS = dt.lanternd_seams


class RecordFix2Tests(unittest.TestCase):
    """Fix round 2 (S-N1, S-N2, S-N3): a later run closes only exact recorded window ids under
    the same lanternd; a record without ids is warned about and dropped; records are validated;
    every state-file write is atomic with signals held."""

    run_item = LeftoverFix1Tests.run_item
    owed = LeftoverFix1Tests.owed
    heal = LeftoverFix1Tests.heal
    record = LeftoverFix1Tests.record

    def test_a_record_without_ids_closes_nothing(self):
        world = FakeAgentWorld()
        world.windows = {9: dt.SETTINGS, 10: dt.COMPANION}
        self.record(world, [], item="44")
        warnings, out = self.heal(world)
        self.assertEqual(world.windows, {9: dt.SETTINGS, 10: dt.COMPANION})
        self.assertFalse([c for c in world.calls if c[:2] == ("mcp", "close_window")])
        self.assertEqual(len(warnings), 1)
        self.assertIn("item 44", warnings[0])
        self.assertEqual(self.owed(world)["windows"], [])

    def test_the_before_set_is_never_persisted(self):
        world = FakeAgentWorld()
        world.windows = {3: dt.COMPANION}
        seen = []
        real = world.mcp_call

        def spy(name, args):
            if name == "open_app":
                seen.append(self.owed(world)["windows"])
            return real(name, args)
        world.mcp_call = spy
        with world.patches(), contextlib.redirect_stdout(io.StringIO()):
            owed = []
            win, reused = dt.agent_open(types.SimpleNamespace(
                call=lambda n, **a: world.mcp_call(n, a)), dt.SETTINGS, owed, "45")
        self.assertEqual(len(seen[0]), 1)
        self.assertEqual(seen[0][0]["ids"], [], "ids recorded before the answer")
        recs = self.owed(world)["windows"]
        self.assertEqual([r["ids"] for r in recs], [[win]])
        self.assertNotIn("before", recs[0])
        self.assertEqual((recs[0]["item"], recs[0]["lanternd"]), ("45", 1000))

    def test_a_failed_item_close_leaves_only_its_id_for_later(self):
        # Item 45's close fails: the record keeps its exact id; he opens another Settings
        # window afterwards; a later run closes only the recorded one.
        world = FakeAgentWorld()
        real = world.mcp_call

        def refuse_close(name, args):
            if name == "close_window":
                return False, {"error": "busy", "message": "m"}
            return real(name, args)
        world.mcp_call = refuse_close
        error, _ = self.run_item(45, world)
        self.assertIsNotNone(error)
        recs = self.owed(world)["windows"]
        self.assertEqual(len(recs), 1)
        mine = recs[0]["ids"]
        self.assertEqual(len(mine), 1)
        world.mcp_call = real
        world.windows[50] = dt.SETTINGS  # his, opened later
        warnings, _ = self.heal(world)
        self.assertEqual(warnings, [])
        self.assertEqual(world.windows, {50: dt.SETTINGS})

    def test_a_lost_answer_gets_exact_ids_from_the_same_runs_diff(self):
        world = FakeAgentWorld()
        real = world.mcp_call
        recorded = []

        def lost(name, args):
            if name == "close_window":
                recorded.append(self.owed(world)["windows"])
            r = real(name, args)
            if name == "open_app":
                raise dt.Fail("lantern mcp: no answer to tools/call within 40 s")
            return r
        world.mcp_call = lost
        error, _ = self.run_item(45, world)
        self.assertIn("no answer", str(error))
        self.assertEqual([r["ids"] for r in recorded[0]], [[world.next_win - 1]])
        self.assertEqual(world.windows, {})

    def test_records_are_validated(self):
        good = {"key": "k", "item": "45", "serial": "20e9318", "pkg": dt.SETTINGS,
                "lanternd": 1000, "ids": [9]}
        bad = [dict(good, pkg="com.example.other"), dict(good, ids=["9"]),
               dict(good, ids=[True]), dict(good, ids=9), dict(good, lanternd="1000"),
               dict(good, lanternd=True), dict(good, serial=5),
               {"serial": "20e9318", "pkg": dt.SETTINGS, "before": [], "lanternd": "1000"},
               "x", None]
        for rec in bad:
            world = FakeAgentWorld()
            world.windows = {9: dt.SETTINGS, 10: "com.example.other"}
            world.state_path.write_text(json.dumps({"agent_owed": {"dumps": [],
                                                                   "windows": [rec]}}))
            warnings, out = self.heal(world)
            self.assertEqual(world.windows, {9: dt.SETTINGS, 10: "com.example.other"}, rec)
            self.assertFalse([c for c in world.calls if c[0] == "mcp start"], rec)
            self.assertEqual(len(warnings), 1, rec)
            self.assertNotIn("com.example.other", warnings[0])
            self.assertEqual(self.owed(world)["windows"], [], rec)
        for dumps in (["20e9318", 5], [["x"]], [""], "20e9318"):
            world = FakeAgentWorld()
            world.state_path.write_text(json.dumps({"agent_owed": {"dumps": dumps,
                                                                   "windows": []}}))
            warnings, _ = self.heal(world)
            self.assertFalse([c for c in world.calls if c[:2] == ("adb", "shell")
                              and c[2] == "rm" and c[-1] != dt.UI_DUMP_44], dumps)
            rms = [c for c in world.calls if c[:3] == ("adb", "shell", "rm")]
            self.assertEqual(len(rms), 1 if dumps == ["20e9318", 5] else 0, dumps)
            self.assertTrue(warnings, dumps)
            self.assertEqual(self.owed(world)["dumps"], [], dumps)
        # The valid one is acted on.
        world = FakeAgentWorld()
        world.windows = {9: dt.SETTINGS}
        world.state_path.write_text(json.dumps({"agent_owed": {"dumps": [], "windows": [good]}}))
        self.assertEqual(self.heal(world)[0], [])
        self.assertEqual(world.windows, {})

    def test_an_interrupted_write_leaves_the_old_file(self):
        world = FakeAgentWorld()
        world.state_path.write_text('{"post_notifications": {"s": true}}\n')
        old = world.state_path.read_text()
        depth = []

        def broken(src, dst):
            depth.append(dt.CLEANUP_DEPTH)
            raise KeyboardInterrupt("signal 15")
        fake_os = types.SimpleNamespace(**dict(
            {k: getattr(os, k) for k in dir(os) if not k.startswith("__")}, replace=broken))
        with patched(dt, suite_state_file=lambda: world.state_path, os=fake_os), \
                self.assertRaises(KeyboardInterrupt):
            dt.update_agent_owed(lambda o: o["dumps"].append("20e9318"))
        self.assertEqual(world.state_path.read_text(), old)
        self.assertEqual(sorted(p.name for p in world.state_path.parent.iterdir()),
                         ["state.json"], "the temp file was left behind")
        self.assertEqual(depth, [1], "the write was not inside cleanup_block")
        self.assertEqual(dt.CLEANUP_DEPTH, 0)
        # A good write replaces the file whole.
        with patched(dt, suite_state_file=lambda: world.state_path):
            dt.update_agent_owed(lambda o: o["dumps"].append("20e9318"))
        self.assertEqual(json.loads(world.state_path.read_text())["agent_owed"]["dumps"],
                         ["20e9318"])

    def test_every_state_writer_is_atomic(self):
        for name in ("update_agent_owed", "post_permission", "restore_permissions"):
            src, _ = _method_source(name)
            self.assertIn("write_suite_state(", src, name)
            self.assertNotIn("write_text", src, name)
        src, _ = _method_source("write_suite_state")
        for needed in ("cleanup_block()", "mkstemp(", "fsync(", "os.replace("):
            self.assertIn(needed, src)


# --- Plan 8b: items 51-54 (Task 5) ------------------------------------------------------------

ITEMS_8B = {51: "agent_clipboard", 52: "agent_notifications", 53: "agent_unlock_when_unlocked",
            54: "agent_unlock_pin_phone"}


def _mutated(name, transform):
    """device_test's function `name` with `transform` applied to (a copy of) its syntax tree,
    compiled with the module's globals (so the tests' patches apply to it)."""
    import ast
    import copy
    tree = ast.parse((HERE / "device_test.py").read_text())
    fn = next(n for n in ast.walk(tree) if isinstance(n, ast.FunctionDef) and n.name == name)
    fn = copy.deepcopy(fn)
    transform(fn)
    mod = ast.Module(body=[fn], type_ignores=[])
    ast.fix_missing_locations(mod)
    ns = {}
    exec(compile(mod, "<mutated>", "exec"), dt.__dict__, ns)
    return ns[name]


def _drop_statements(containing):
    """A transform removing every statement of a function's top level whose source holds
    `containing`."""
    import ast

    def transform(fn):
        before = len(fn.body)
        fn.body = [s for s in fn.body if containing not in ast.unparse(s)]
        assert len(fn.body) < before, f"no top-level statement holds {containing!r}"
    return transform


def _replaced(old, new):
    """A transform replacing `old` by `new` once in a function's source (as ast.unparse writes
    it): a loosened check."""
    import ast

    def transform(fn):
        src = ast.unparse(fn)
        assert src.count(old) == 1, f"{old!r} found {src.count(old)} times"
        fn.body = ast.parse(src.replace(old, new)).body[0].body
    return transform


# Where a value may reach a person or a file: these calls, any f-string, any raise.
_SINKS = {"note", "print", "check", "abort_if", "ask", "Fail", "Abort", "CannotJudge", "open"}
_FILE_WRITES = {"write", "write_text", "write_bytes", "writelines", "dump"}


def _sink_uses(node, names):
    """The sinks (as source text) in `node` that `names` reach: a call of _SINKS or a file write
    with one of `names` in its arguments, an f-string holding one, a raise mentioning one."""
    import ast

    def mentions(n):
        return any(isinstance(x, ast.Name) and x.id in names for x in ast.walk(n))
    out = []
    for n in ast.walk(node):
        if isinstance(n, ast.Call):
            f = n.func
            sink = (isinstance(f, ast.Name) and f.id in _SINKS) or (
                isinstance(f, ast.Attribute) and f.attr in _FILE_WRITES)
            if sink and any(mentions(a) for a in list(n.args) + [k.value for k in n.keywords]):
                out.append(ast.unparse(n))
        elif isinstance(n, ast.JoinedStr) and mentions(n):
            out.append(ast.unparse(n))
        elif isinstance(n, ast.Raise) and n.exc is not None and mentions(n.exc):
            out.append(ast.unparse(n))
    return out


def _cleanup_call(node):
    """The `cleanup(ok, ...)` call in the item's `finally: with cleanup_block():`."""
    import ast
    tries = [n for n in ast.walk(node) if isinstance(n, ast.Try) and n.finalbody]
    assert len(tries) == 1, "one try/finally"
    calls = [n for n in ast.walk(tries[0].finalbody[0]) if isinstance(n, ast.Call)
             and isinstance(n.func, ast.Name) and n.func.id == "cleanup"]
    assert len(calls) == 1, "one cleanup(...) call"
    return calls[0]


class Fake8bWorld(FakeAgentWorld):
    """Items 51-54 against fakes: FakeAgentWorld plus the five 8b tools, the phone's clipboard
    and lock, Klipper, settings.toml, the companion's test notifications, Lantern's notices on
    the bus (a fake NotifyMonitor), the tray and his manual steps (`ask`). By default every item
    passes; `calls` records every outside effect in order."""

    EARLIER = "Lantern test earlier phone clip 6620"
    PC = "Lantern test PC clip 3391"
    NAME = "Lantern test phone"
    DISPLAY = "55"

    def __init__(self):
        super().__init__()
        self.phone_clip = {"text": self.EARLIER, "sensitive": False}
        self.pc = self.PC
        self.klipper_reads = 0
        self.klipper_changes_after = None  # Klipper's text changes after this many reads
        self.locked = False
        self.unreadable = False  # the lock reads unknown until the item's KEYCODE_SLEEP
        self.slept = False
        self.stretch = False
        self.agent_lock_order = "locked first"  # "state first": lock_state before locked{agent}
        self.other_stretch = None  # e.g. "clip": a stretch some other path opened first
        d = Path(tempfile.mkdtemp(dir=SCRATCH))
        self.settings = d / "settings.toml"
        self.settings.write_text("screen_off = true\n")
        self.record = {"name": self.NAME, "remember_pin": False}
        self.notifs = {}  # test notification id -> {"key", "package", "title", "marker"}
        self.next_key = 1
        self.fire_display = self.DISPLAY
        self.bus = []  # monitor_calls-shaped Notify dicts of Lantern's notices
        self.bus_signals = []
        self.next_nid = 300
        self.notice = None  # the id of the "Unlock your" notice on screen
        self.dismissed = False
        self.renotify_after_dismiss = False
        self.late_renotify = False  # the notice comes back only after the tray is read
        self.unlock_row = True
        self.he_dismisses = True
        self.he_clicks_enter_pin = False  # F6: he clicks Enter PIN… instead of the ×
        self.he_types_pin = True
        self.he_unlocks_by_hand = False
        self.owed_at_open = []
        # Fix 1 F4: one knob per key check of items 51-54 (each test makes the item fail with
        # that check's own message).
        self.answers = {}  # (tool, nth call from 1) -> (ok, body) answered instead
        self.counts = {}  # tool -> calls so far
        self.listed_locked = None  # list_phones' `locked`, else the stretch
        self.test_screen_reset_by_open = False  # a new companion link disables it again
        self.companion_field = True  # the test screen's tree has its editable field
        self.paste_lost = False  # the paste never reaches the test screen
        self.write_lines = 1  # times the helper logs an agent write
        self.write_leaks = False  # the helper logs a line holding the written text
        self.write_lock_lines = []  # helper lines logged with each agent write
        self.unlock_lines = []  # helper lines logged before each unlock_phone's answer
        self.notif_package = dt.COMPANION
        self.notif_listed_twice = False
        self.opened_stay_listed = False
        self.second_fire_display = None
        self.double_notice = False  # step 3's call shows two notices
        self.renotify_unreplaced = False  # later calls Notify again with replaces 0
        self.router_line = False  # the helper logs `router: unlock requested` in step 4
        self.stays_locked_after_pin = False
        self.unlocks_by_hand_at_dismiss = False
        # Final wave S-N1: his click's ActionInvoked lands after the NotificationClosed his
        # click caused, at the 5a unlock_phone ("5a call") or at the tray read ("tray").
        self.late_click_at = None
        self.dismissed_nid = None
        # Final wave S-N2: what Klipper's text changes to (klipper_changes_after): his own new
        # copy, or "leak": the phone's current text (the item's written text reaching the PC).
        self.klipper_change = "his copy"
        # Final wave S-N3: loosened checks.
        self.stretch_first = None  # e.g. "clip": a non-agent stretch line before the agent's
        self.readback_sensitive = False  # read_clipboard flags the item's written text

    def log(self, msg):
        self.logcat.append(("lantern", msg))

    def effects(self):
        """The calls that change something (a refusal must come before every one)."""
        return [c for c in self.calls
                if c[0] in ("mcp start", "monitor start", "klipper set", "test screen",
                            "test_notify")
                or c[:3] == ("adb", "shell", "input")]

    # -- the phone's lock and Lantern's notice
    def lock_read(self, serial=None):
        if self.unreadable and not self.slept:
            return None
        return self.locked

    def show_notice(self):
        if self.notice is None and (not self.dismissed or self.renotify_after_dismiss):
            for _ in range(2 if self.double_notice else 1):
                nid = self.next_nid
                self.next_nid += 1
                self.bus.append({"member": "Notify", "app": "Lantern", "icon": "", "replaces": 0,
                                 "summary": f"Unlock your {self.record['name']}", "body": "",
                                 "actions": ["default", "Enter PIN…"], "hints": {}, "id": nid})
                if self.notice is None:
                    self.notice = nid

    # -- the 8b tools
    def mcp_call(self, name, args):
        if name == "read_tree" and not self.companion_field \
                and self.windows.get(args.get("window")) == dt.COMPANION:
            self.calls.append(("mcp", name, dict(args)))
            return True, {"window": args["window"], "snapshot": 1, "width": 721,
                          "height": 1447, "truncated": False,
                          "elements": [{"id": "1:0", "flags": []}]}
        if name in ("unlock_phone", "read_clipboard", "write_clipboard", "list_notifications",
                    "open_notification", "list_phones") or (name == "press_key"
                                                           and args.get("key") == 279):
            self.calls.append(("mcp", name, dict(args)))
            n = self.counts[name] = self.counts.get(name, 0) + 1
            if (name, n) in self.answers:
                return self.answers[(name, n)]
            if name in self.refuse:
                return False, self.refuse[name]
            return getattr(self, "tool_" + name)(args)
        return super().mcp_call(name, args)

    def late_click(self, at):
        if self.late_click_at == at and self.dismissed_nid is not None:
            self.bus_signals.append({"member": "ActionInvoked", "id": self.dismissed_nid,
                                     "action": "default"})
            self.late_click_at = None

    def tool_unlock_phone(self, args):
        if self.dismissed:
            self.late_click("5a call")
        for line in self.unlock_lines:
            self.log(line)
        if self.router_line and self.locked and self.stretch:
            self.log("router: unlock requested")
        if self.renotify_unreplaced and self.locked and self.stretch and self.notice is not None:
            self.bus.append(dict(self.bus[-1], replaces=0, id=self.next_nid))
            self.next_nid += 1
        if not self.locked:
            self.log("lock: agent query: unlocked")
            return True, {"serial": args["serial"], "outcome": "already_unlocked"}
        if not self.stretch:
            if self.other_stretch:
                self.log(f"lock: phone locked ({self.other_stretch})")
            elif self.agent_lock_order == "state first":
                self.log("lock: agent query: locked")
                self.log("lock: phone locked (agent)")
                self.stretch = True
                self.show_notice()
                return True, self.waiting(args)
            else:
                if self.stretch_first:
                    self.log(f"lock: phone locked ({self.stretch_first})")
                self.log("lock: phone locked (agent)")
            self.stretch = True
        self.log("lock: agent query: locked")
        self.show_notice()
        return True, self.waiting(args)

    def waiting(self, args):
        return {"serial": args["serial"], "outcome": "waiting", "detail": "no saved PIN",
                "note": "Lantern has made the lock known: its unlock notice is shown unless the "
                        "user dismissed it, and the tray's Unlock row remains. The user unlocks the "
                        "phone. Call unlock_phone again to check."}

    def locked_error(self):
        self.show_notice()
        return False, {"error": "locked",
                       "message": "phone locked; unlock attempted: waiting (no saved PIN)"}

    def tool_read_clipboard(self, args):
        if self.locked:
            return self.locked_error()
        text = self.phone_clip["text"]
        sensitive = self.phone_clip["sensitive"]
        if self.readback_sensitive and str(text).startswith(dt.CLIP_TAG):
            sensitive = True
        return True, {"serial": args["serial"], "text": text, "sensitive": sensitive}

    def tool_write_clipboard(self, args):
        if self.locked:
            return self.locked_error()
        self.phone_clip = {"text": args["text"], "sensitive": False}
        for line in self.write_lock_lines:
            self.log(line)
        for _ in range(self.write_lines):
            self.log(f"clip: agent write ({len(args['text'])} chars) set on the phone")
        if self.write_leaks:
            self.log(f"clip: debug {args['text']}")
        return True, {"serial": args["serial"], "written": True}

    def tool_list_notifications(self, args):
        listed = [{"key": n["key"], "package": n["package"], "user": 0, "title": n["title"],
                   "text": "Synthetic", "when": 1} for n in self.notifs.values()]
        if self.notif_listed_twice:
            listed += [dict(e) for e in listed]
        return True, {"serial": args["serial"], "notifications": listed}

    def tool_open_notification(self, args):
        owed = json.loads(self.state_path.read_text())["agent_owed"]["windows"]
        self.owed_at_open.append([(r["item"], r["pkg"], r["ids"]) for r in owed])
        found = [(nid, n) for nid, n in self.notifs.items() if n["key"] == args["key"]]
        if not found:
            return False, {"error": "no_notification", "message": "m"}
        nid, n = found[0]
        wins = [w for w, p in self.windows.items() if p == dt.COMPANION]
        if wins:
            w, reused = wins[0], True
        else:
            w, reused = self.next_win, False
            self.next_win += 1
            self.windows[w] = dt.COMPANION
        display = self.fire_display
        if reused and self.second_fire_display is not None:
            display = self.second_fire_display
        self.logcat.append(("LanternTest", f"notif={n['marker']} display={display}"))
        if not self.opened_stay_listed:
            del self.notifs[nid]
        return True, {"op": "opened", "win": w, "reused": reused}

    def tool_list_phones(self, args):
        return True, {"op": "phones", "phones": [
            {"serial": dt.SERIAL, "name": self.NAME, "state": "ready",
             "locked": self.stretch if self.listed_locked is None else self.listed_locked,
             "windows": []}]}

    def tool_press_key(self, args):
        check = self.windows.get(args["window"]) == dt.COMPANION
        if check and not self.paste_lost:
            self.logcat.append(("LanternTest", f"text={self.phone_clip['text']}"))
        return True, {"op": "done", "win": args["window"], "w": 721, "h": 1447}

    # -- his desktop and the phone's shell
    def klipper(self, *args):
        if args[0] == "getClipboardContents":
            self.klipper_reads += 1
            if self.klipper_changes_after is not None and \
                    self.klipper_reads > self.klipper_changes_after:
                self.pc = "Lantern test his new copy" if self.klipper_change == "his copy" \
                    else self.phone_clip["text"]
            self.calls.append(("klipper get",))
            return self.pc + "\n"
        self.calls.append(("klipper set", args[1]))
        self.pc = args[1]
        return ""

    def test_notify(self, op, nid, title=None, text=None, marker=None, serial=None):
        self.calls.append(("test_notify", op, nid))
        if op == "post":
            self.notifs[nid] = {"key": f"0123456789abcdef0123456789abcd{self.next_key:02d}",
                                "package": self.notif_package, "title": title,
                                "marker": marker}
            self.next_key += 1
        else:
            self.notifs.pop(nid, None)

    def ask(self, msg):
        self.calls.append(("ask", msg))
        if msg.startswith("Dismiss") and self.unlocks_by_hand_at_dismiss:
            self.locked = False
        if msg.startswith("Dismiss") and self.he_dismisses and self.notice is not None:
            if self.he_clicks_enter_pin:
                self.bus_signals.append({"member": "ActionInvoked", "id": self.notice,
                                         "action": "default"})
            self.bus_signals.append({"member": "NotificationClosed", "id": self.notice,
                                     "reason": 2})
            self.dismissed_nid = self.notice
            self.notice = None
            self.dismissed = True
        if "type the PIN" in msg and self.he_types_pin:
            if self.he_unlocks_by_hand:
                self.locked = False
                return
            self.log("unlock: start")
            self.log("unlock: ok in 1500 ms")
            if self.stays_locked_after_pin:
                return
            self.locked = False
            self.log("lock: phone unlocked (PIN)")
            self.stretch = False

    def adb(self, *args, timeout=20, serial=None):
        if args == ("shell", "input", "keyevent", "KEYCODE_SLEEP"):
            self.calls.append(("adb",) + args)
            self.locked = True
            self.slept = True
            return ""
        return super().adb(*args, timeout=timeout, serial=serial)

    def monitor(self, tag):
        world = self

        class Mon:
            def __enter__(self):
                world.calls.append(("monitor start", tag))
                return self

            def __exit__(self, *exc):
                world.calls.append(("monitor stop",))
                return False

            def calls(self):
                return [dict(c) for c in world.bus]

            def notifies(self):
                return [(c["summary"], c["actions"]) for c in world.bus]

            def matching(self, summary, since=0):
                return [n for n in self.notifies()[since:] if n[0] == summary]

            def signals(self):
                return list(world.bus_signals)
        return Mon()

    def tray_rows(self, name):
        self.late_click("tray")
        if self.late_renotify and self.dismissed:
            self.renotify_after_dismiss = True
            self.show_notice()
        # dbusmenu's label: a `_` is a mnemonic marker, so the tray writes a literal one as `__`.
        label = f"Unlock {self.record['name']}…".replace("_", "__")
        return {101: (label, None)} if self.unlock_row else {}

    def patches(self, **extra):
        p = dict(klipper=self.klipper, settings_file=lambda: self.settings,
                 device_locked=self.lock_read,
                 device_record=lambda serial=None: dict(self.record),
                 test_notify=self.test_notify, post_permission=lambda serial=None: True,
                 entry_for=lambda *a, **k: "entry",
                 display_ids=lambda serial=None: ["0", self.DISPLAY],
                 NotifyMonitor=self.monitor, ask=self.ask, do_not_disturb=lambda: False,
                 tray_name=lambda: "tray", tray_rows=self.tray_rows, MANUAL_RUN=True,
                 MANUAL_WAIT=2, DISMISS_WAIT=2, QUIET=0.05, UNLOCK_LOG_GRACE=0.05,
                 CLIP_PC_QUIET=0.05, SETTINGS_APPLY=0.01, FOCUS_SETTLE=0.05, POSTED={},
                 test_activity_listed=lambda serial=None: not (
                     self.test_screen_reset_by_open and dt.COMPANION in self.windows.values()),
                 FIELD_WAIT=0.6, PASTE_WAIT=0.6, LIST_WAIT=0.6, FIRE_WAIT=0.6,
                 NOTIF_GONE_WAIT=0.6, HELPER_LOG_WAIT=0.6, LOCK_CHANGE_WAIT=0.6, NOTICE_WAIT=0.6)
        p.update(extra)
        return super().patches(**p)


class Plan8bItemsTests(unittest.TestCase):
    def run_item(self, n, world=None, fn=None, **extra):
        world = world or Fake8bWorld()
        if n == 54:
            extra.setdefault("SERIAL", "ZD222LMDFV")
        out = io.StringIO()
        with world.patches(**extra), contextlib.redirect_stdout(out):
            error = None
            suite = dt.Suite.__new__(dt.Suite)
            try:
                if fn is None:
                    getattr(suite, ITEMS_8B[n])()
                else:
                    fn(suite)
            except dt.Fail as e:
                error = e
        return world, error, out.getvalue()

    def test_items_51_54_registered(self):
        for n, name in ITEMS_8B.items():
            self.assertEqual(dt.ITEMS.index(name) + 1, n, name)
            self.assertTrue(callable(getattr(dt.Suite, name)), name)
            self.assertNotIn(name, dt.PAIR)
            self.assertNotIn(name, dt.EXPLICIT)
        self.assertEqual(len(dt.ITEMS), 60)
        for name in ("agent_clipboard", "agent_notifications", "agent_unlock_when_unlocked"):
            self.assertNotIn(name, dt.MANUAL, f"{name} is automatic")
            self.assertNotIn(name, dt.STEPS)
            self.assertIn(name, dt.default_items(manual=False, pair=False))
        self.assertIn("agent_unlock_pin_phone", dt.MANUAL)
        self.assertIn("agent_unlock_pin_phone", dt.STEPS)
        self.assertNotIn("agent_unlock_pin_phone", dt.default_items(manual=False, pair=False))
        self.assertIn("agent_unlock_pin_phone", dt.default_items(manual=True, pair=False))
        self.assertEqual(dt.manual_plan(["agent_unlock_pin_phone"])[0],
                         "[54] agent_unlock_pin_phone:")
        steps = " ".join(dt.STEPS["agent_unlock_pin_phone"])
        for want in ("ZD222LMDFV", "unlocked", ">>>", "Enter PIN…", "once", "lockout",
                     "Try again", "Unlock", "by hand", "Dismiss"):
            self.assertIn(want, steps)
        # 51 and 52 open windows through agent_open's records: they are agent items (the final
        # cleanup stops what they opened); 53 and 54 open none.
        self.assertTrue({"agent_clipboard", "agent_notifications"} <= dt.AGENT_ITEMS)
        for n in (52, 54):
            self.assertIn(str(n), dt.LOCKED_WARNING)
        # 52 refuses --nested and a locked desktop before touching anything.
        suite = dt.Suite.__new__(dt.Suite)
        touched = []
        quiet = dict(wait_ready=lambda *a, **k: touched.append("wait_ready"),
                     status=lambda: touched.append("status") or {},
                     adb=lambda *a, **k: touched.append("adb"),
                     McpClient=lambda *a: touched.append("mcp"))
        for over, want in ((dict(NESTED=object(), desktop_locked=lambda: False), "--nested"),
                           (dict(NESTED=None, desktop_locked=lambda: True), "unlock")):
            with patched(dt, **quiet, **over), self.assertRaises(dt.Fail) as cm:
                suite.agent_notifications()
            self.assertIn(want, str(cm.exception))
            self.assertIn("item 52", str(cm.exception))
        self.assertEqual(touched, [])

    def test_every_8b_item_passes_against_the_fake_world(self):
        for n in ITEMS_8B:
            with self.subTest(n):
                world, error, out = self.run_item(n)
                self.assertIsNone(error, f"item {n}: {error}")
                self.assertEqual(world.windows, {}, f"item {n} left a window")
                self.assertIn(("mcp close",), world.calls, n)
                for secret in (Fake8bWorld.EARLIER, Fake8bWorld.PC, "Synthetic"):
                    self.assertNotIn(secret, out, f"item {n} printed a private text")
                self.assertFalse(world.locked, n)

    # -- 51

    def test_item_51_restores_pc_clipboard_first(self):
        import ast
        src, node = _method_source("agent_clipboard")
        call = _cleanup_call(node)
        first = call.args[1]
        self.assertIsInstance(first, ast.Tuple)
        self.assertEqual(first.elts[0].value, "restore the PC clipboard")
        labels = [a.elts[0].value for a in call.args[1:] if isinstance(a, ast.Tuple)]
        self.assertEqual(labels[:3], ["restore the PC clipboard", "restore settings.toml",
                                      "put the phone's clipboard back"])
        # Flow: Klipper's text changes under the item (his copy, or a leak): the item fails,
        # and its cleanup's first effect puts back the text saved at the start.
        world = Fake8bWorld()
        world.klipper_changes_after = 2
        world.klipper_change = "leak"
        world, error, _ = self.run_item(51, world)
        self.assertIn("Klipper", str(error))
        sets = [i for i, c in enumerate(world.calls) if c[0] == "klipper set"]
        self.assertTrue(sets, "Klipper was never put back")
        failed_at = max(i for i, c in enumerate(world.calls) if c == ("klipper get",))
        effects = [c for c in world.calls[failed_at + 1:] if c[0] != "klipper get"]
        self.assertEqual(effects[0], ("klipper set", Fake8bWorld.PC))
        # Without that step the same run never puts Klipper back: the test above would fail.
        def drop_first_step(fn):
            for n in ast.walk(fn):
                if isinstance(n, ast.Call) and getattr(n.func, "id", None) == "cleanup":
                    del n.args[1]
        world = Fake8bWorld()
        world.klipper_changes_after = 2
        world.klipper_change = "leak"
        world, error, _ = self.run_item(51, world, fn=_mutated("agent_clipboard",
                                                               drop_first_step))
        self.assertNotIn(("klipper set", Fake8bWorld.PC), world.calls)

    def test_item51_passing_run_does_not_write_klipper(self):
        """Fix 1 F3: Klipper unchanged all along: the cleanup reads it and writes nothing (a set
        would make a new PC selection, which lanternd sends to every live phone)."""
        world, error, out = self.run_item(51)
        self.assertIsNone(error)
        self.assertEqual([c for c in world.calls if c[0] == "klipper set"], [])
        self.assertEqual(world.pc, Fake8bWorld.PC)
        self.assertNotIn("restored the PC clipboard", out)

    def test_item51_changed_pc_text_is_restored(self):
        """Fix 1 F3: Klipper's text changed under the item to the item's own text (a leak): the
        cleanup puts back the text saved before the item, once."""
        world = Fake8bWorld()
        world.klipper_changes_after = 2
        world.klipper_change = "leak"
        world, error, out = self.run_item(51, world)
        self.assertIn("Klipper", str(error))
        self.assertEqual([c for c in world.calls if c[0] == "klipper set"],
                         [("klipper set", Fake8bWorld.PC)])
        self.assertEqual(world.pc, Fake8bWorld.PC)
        self.assertIn("restored the PC clipboard", out)

    def test_item51_never_overwrites_his_own_new_copy(self):
        """Final wave S-N2: Klipper's text changed under the item to a text without the item's
        `lantern-agent-` tag (his own copy, made during the item): the item fails, and the
        cleanup leaves his copy and says it did not restore."""
        world = Fake8bWorld()
        world.klipper_changes_after = 2
        world, error, out = self.run_item(51, world)
        self.assertIn("Klipper", str(error))
        self.assertEqual([c for c in world.calls if c[0] == "klipper set"], [])
        self.assertEqual(world.pc, "Lantern test his new copy")
        self.assertNotIn("restored the PC clipboard", out)
        self.assertIn("not restored", out)
        self.assertNotIn("Lantern test his new copy", out)

    def test_item_51_never_prints_clipboard_text(self):
        import ast
        src, node = _method_source("agent_clipboard")
        self.assertIn("prior", src)
        self.assertEqual(_sink_uses(node, {"prior"}), [])
        # `prior` (the phone's earlier clipboard, kept in memory for the restore) is bound once
        # and never copied into another name.
        binds = [n for n in ast.walk(node) if isinstance(n, (ast.Assign, ast.AugAssign,
                                                             ast.AnnAssign, ast.NamedExpr))
                 and any(isinstance(x, ast.Name) and x.id == "prior"
                         for x in ast.walk(n.value) if n.value is not None)]
        self.assertEqual(binds, [], [ast.unparse(b) for b in binds])
        # The checker sees each kind of leak.
        leaky = ast.parse("def f():\n    note(f'{prior}')\n    check(x, prior['text'])\n"
                          "    path.write_text(prior['text'])\n    raise Fail(str(prior))\n")
        # (an f-string inside a sink, and a raise of a Fail, are each found twice)
        self.assertEqual(len(_sink_uses(leaky, {"prior"})), 6)
        self.assertEqual(_sink_uses(ast.parse("def f():\n    send(prior)\n"), {"prior"}), [])
        # Flow: the phone's earlier text is written back, never printed.
        world, error, out = self.run_item(51)
        self.assertIsNone(error)
        self.assertNotIn(Fake8bWorld.EARLIER, out)
        self.assertEqual(world.phone_clip["text"], Fake8bWorld.EARLIER, "not put back")
        self.assertEqual(world.pc, Fake8bWorld.PC)
        self.assertEqual(world.settings.read_text(), "screen_off = true\n")

    def test_item_51_aborts_before_writing_an_unrestorable_clip(self):
        for clip in ({"text": "Lantern test pw", "sensitive": True},
                     {"text": None, "sensitive": False}, {"text": "", "sensitive": False}):
            with self.subTest(clip):
                world = Fake8bWorld()
                world.phone_clip = dict(clip)
                world, error, out = self.run_item(51, world)
                self.assertIsInstance(error, dt.CannotJudge)
                self.assertNotIn("write_clipboard", [c[1] for c in world.calls if c[0] == "mcp"])
                self.assertNotIn("Lantern test pw", out)

    def test_item_51_refuses_a_locked_or_unreadable_phone_first(self):
        for knob, want in (("locked", "is locked"), ("unreadable", "unreadable")):
            world = Fake8bWorld()
            setattr(world, knob, True)
            world, error, _ = self.run_item(51, world)
            self.assertIn(want, str(error))
            self.assertEqual(world.effects(), [])
            self.assertNotIn(("klipper get",), world.calls)

    def test_item_51_judges_its_steps(self):
        # The helper's log must show the agent's write once and no echo to the PC.
        world = Fake8bWorld()
        orig = world.tool_write_clipboard

        def echo(args):
            r = orig(args)
            world.log(f"clip: phone copy ({len(args['text'])} chars) sent to the PC")
            return r
        world.tool_write_clipboard = echo
        _, error, _ = self.run_item(51, world)
        self.assertIn("phone copy", str(error))
        # A read that answers another text fails step 2.
        world = Fake8bWorld()
        world.refuse["read_clipboard"] = None
        orig_read = world.tool_read_clipboard
        reads = []

        def read(args):
            reads.append(1)
            ok, body = orig_read(args)
            if len(reads) == 2:
                body = dict(body, text="Lantern test other")
            return ok, body
        del world.refuse["read_clipboard"]
        world.tool_read_clipboard = read
        _, error, _ = self.run_item(51, world)
        self.assertIn("read_clipboard", str(error))
        # Klipper changing late (after the paste) still fails.
        world = Fake8bWorld()
        world.klipper_changes_after = 3
        _, error, _ = self.run_item(51, world)
        self.assertIn("Klipper", str(error))

    # -- 52

    def test_item_52_opens_and_reuses_its_window_and_cancels_before_the_screen(self):
        world, error, out = self.run_item(52)
        self.assertIsNone(error)
        opens = [c for c in world.calls if c[:2] == ("mcp", "open_notification")]
        self.assertEqual(len(opens), 2)
        # The spawn is owed before its answer: a record of item 52 for the companion.
        self.assertEqual([(i, p) for i, p, _ in world.owed_at_open[0]], [("52", dt.COMPANION)])
        cancels = [i for i, c in enumerate(world.calls) if c[:2] == ("test_notify", "cancel")]
        self.assertEqual(sorted(world.calls[i][2] for i in cancels), list(dt.TEST_IDS_52))
        screen_off = world.calls.index(("test screen", False))
        self.assertTrue(all(i < screen_off for i in cancels))
        self.assertEqual(world.notifs, {})

    def test_item_52_reads_the_focused_display_again_after_the_open_settles(self):
        """Fix 1 F5: after each open the phone's focused display is read at once and again
        FOCUS_SETTLE s later; both are printed (an observation, not a pass condition)."""
        world = Fake8bWorld()
        reads = []
        focus = iter(["7", "55", "7", "55"] + ["9"] * 10)

        def top(serial=None):
            reads.append(time.monotonic())
            return next(focus)
        world, error, out = self.run_item(52, world, top_focused_display=top, FOCUS_SETTLE=0.2)
        self.assertIsNone(error)
        self.assertEqual(len(reads), 4)
        self.assertGreaterEqual(reads[1] - reads[0], 0.2)
        self.assertGreaterEqual(reads[3] - reads[2], 0.2)
        lines = [l for l in out.splitlines() if "focused display" in l]
        self.assertEqual(len(lines), 2, lines)
        for l in lines:
            self.assertIn("7 at once, 55 0.2 s later", l)
        # Not a pass condition: the same display after the open still passes.
        world, error, _ = self.run_item(52, Fake8bWorld(), top_focused_display=lambda s=None: "55")
        self.assertIsNone(error)

    def test_item_52_judges_display_focus_and_list(self):
        world = Fake8bWorld()
        world.fire_display = "0"
        _, error, _ = self.run_item(52, world)
        self.assertIn("display 0", str(error))
        world = Fake8bWorld()
        flips = iter(["org.kde.konsole", "lantern." + dt.COMPANION] + ["x"] * 50)
        _, error, _ = self.run_item(52, world, active_class=lambda: next(flips))
        self.assertIn("active window", str(error))
        # A companion window already open: refused before posting anything.
        world = Fake8bWorld()
        world.windows[3] = dt.COMPANION
        _, error, _ = self.run_item(52, world)
        self.assertIn("companion window", str(error))
        self.assertEqual([c for c in world.calls if c[0] == "test_notify"
                          or c == ("test screen", True)], [], "a refusal changed something first")

    # -- 53

    def test_item_53_judges_the_answer_and_the_helper_log(self):
        world = Fake8bWorld()
        world.locked = True
        _, error, _ = self.run_item(53, world)
        self.assertIn("is locked", str(error))
        self.assertEqual(world.effects(), [])
        world = Fake8bWorld()
        orig = world.tool_unlock_phone
        world.tool_unlock_phone = lambda args: (world.log("lock: phone locked (agent)"),
                                                orig(args))[1]
        _, error, _ = self.run_item(53, world)
        self.assertIn("lock: phone locked", str(error))

    def test_agent_stretch_problems(self):
        f = dt.agent_stretch_problems
        self.assertEqual(f([]), [])
        self.assertEqual(f(["lock: agent query: unlocked"]), [])
        self.assertEqual(f(["lock: phone locked (agent)", "lock: agent query: locked"]), [])
        self.assertEqual(f(["lock: phone locked (clip)", "lock: agent query: locked"]), [])
        self.assertTrue(f(["lock: agent query: locked", "lock: phone locked (agent)"]))
        self.assertTrue(f(["lock: phone locked (agent)"]))
        self.assertTrue(f(["lock: phone locked (agent)", "lock: phone unlocked"]))
        self.assertTrue(f(["lock: phone locked (clip)", "lock: phone unlocked",
                           "lock: agent query: locked"]))
        self.assertEqual(f(["lock: phone locked (agent)", "lock: agent query: locked",
                            "lock: phone unlocked (PIN)", "lock: agent query: unlocked"]), [])

    # -- 54

    def test_item_54_refusals(self):
        """Each refusal comes before any change, and each fails when its guard is removed."""
        cases = [
            ("nested", dict(NESTED=object()), None, "--nested"),
            ("manual", dict(MANUAL_RUN=False), None, "--manual"),
            ("serial", dict(SERIAL="20e9318"), None, "LANTERN_SERIAL=ZD222LMDFV"),
            ("desktop", dict(desktop_locked=lambda: True), None, "Plasma session is locked"),
            ("dnd", dict(do_not_disturb=lambda: True), None, "Do Not Disturb"),
            ("phone locked", {}, "locked", "the Motorola is locked"),
            ("phone unknown", {}, "unreadable", "lock state is unreadable"),
            ("remember", {}, "remember", "Remember"),
            ("sync off", {}, "sync", "clipboard_sync is off"),
        ]
        for what, over, knob, want in cases:
            with self.subTest(what):
                def world_for():
                    world = Fake8bWorld()
                    if knob == "locked":
                        world.locked = True
                    elif knob == "unreadable":
                        world.unreadable = True
                    elif knob == "remember":
                        world.record["remember_pin"] = True
                    elif knob == "sync":
                        world.settings.write_text("clipboard_sync = false\n")
                    return world
                world, error, _ = self.run_item(54, world_for(), **over)
                self.assertIsInstance(error, dt.Fail, what)
                self.assertIn(want, str(error), what)
                self.assertIn("item 54", str(error), what)
                self.assertEqual(world.effects(), [], what)
                # Without the guard the item goes on (or fails elsewhere).
                fn = _mutated("agent_unlock_pin_phone", _drop_statements(want))
                world, error, _ = self.run_item(54, world_for(), fn=fn, **over)
                self.assertFalse(error is not None and want in str(error),
                                 f"{what}: still refused without its guard")

    def test_item_54_types_no_pin_itself(self):
        import ast
        src, node = _method_source("agent_unlock_pin_phone")
        self.assertNotRegex(src, r"input\W+text")
        self.assertNotIn("2468", src)
        for n in ast.walk(node):
            if isinstance(n, ast.Constant) and isinstance(n.value, str):
                self.assertNotEqual(n.value, "unlock", "an `unlock` frame")
                self.assertNotRegex(n.value, r"(?<![A-Za-z0-9])\d{4,}(?![A-Za-z0-9])")
            if isinstance(n, ast.Constant) and type(n.value) is int:
                self.assertLess(n.value, 1000, "a number that could be a PIN")
            if isinstance(n, ast.Call) and getattr(n.func, "id", None) == "adb":
                self.assertEqual([ast.literal_eval(a) for a in n.args],
                                 ["shell", "input", "keyevent", "KEYCODE_SLEEP"])
        # The flow types nothing: its only shell input is the sleep key.
        world, error, _ = self.run_item(54)
        self.assertIsNone(error)
        inputs = [c for c in world.calls if c[:3] == ("adb", "shell", "input")]
        self.assertEqual(inputs, [("adb", "shell", "input", "keyevent", "KEYCODE_SLEEP")])

    def test_item_54_judges_the_notice_and_the_unlock(self):
        # Lantern's agent lock read must send locked{agent} before its lock_state (ruling C2).
        world = Fake8bWorld()
        world.agent_lock_order = "state first"
        _, error, _ = self.run_item(54, world)
        self.assertIn("lock_state", str(error))
        # A stretch some other path opened first can't show the agent's.
        world = Fake8bWorld()
        world.other_stretch = "clip"
        _, error, _ = self.run_item(54, world)
        self.assertIn("opened by", str(error))
        # The dismissed notice must not come back on the next ask: checked after that ask, and
        # again before step 6 (a late Notify is caught too).
        world = Fake8bWorld()
        world.renotify_after_dismiss = True
        _, error, _ = self.run_item(54, world)
        self.assertIn("step 5a: unlock_phone brought back", str(error))
        world = Fake8bWorld()
        world.late_renotify = True
        _, error, _ = self.run_item(54, world)
        self.assertIn("step 6: unlock_phone brought back", str(error))
        # The tray's Unlock row stays.
        world = Fake8bWorld()
        world.unlock_row = False
        _, error, _ = self.run_item(54, world)
        self.assertIn("Unlock row", str(error))
        # He never dismisses it: the observation ends at DISMISS_WAIT.
        world = Fake8bWorld()
        world.he_dismisses = False
        t0 = time.monotonic()
        _, error, _ = self.run_item(54, world)
        self.assertIn("dismissed", str(error))
        self.assertLess(time.monotonic() - t0, 10)
        # He unlocks the phone by hand: the item says so at once, not at MANUAL_WAIT.
        world = Fake8bWorld()
        world.he_unlocks_by_hand = True
        t0 = time.monotonic()
        _, error, out = self.run_item(54, world, MANUAL_WAIT=60)
        self.assertIsInstance(error, dt.Abort)
        self.assertIn("by hand", str(error))
        self.assertLess(time.monotonic() - t0, 10)

    def test_item_54_step_5a_a_click_on_the_notice_is_not_a_dismissal(self):
        """Fix 1 F6: a NotificationClosed after an ActionInvoked for the notice is the close that
        follows his click (Enter PIN… or the body), not his dismissal: step 5a ends at once."""
        f = dt.notice_dismissed

        class Mon:
            def __init__(self, sigs):
                self.sigs = sigs

            def signals(self):
                return self.sigs
        closed = {"member": "NotificationClosed", "id": 7, "reason": 2}
        clicked = {"member": "ActionInvoked", "id": 7, "action": "default"}
        self.assertTrue(f(Mon([closed]), 7))
        self.assertFalse(f(Mon([clicked, closed]), 7))
        self.assertTrue(f(Mon([{**clicked, "id": 8}, closed]), 7))
        self.assertFalse(f(Mon([{**closed, "reason": 1}]), 7))
        self.assertFalse(f(Mon([{**closed, "reason": 3}]), 7))
        world = Fake8bWorld()
        world.he_clicks_enter_pin = True
        t0 = time.monotonic()
        world, error, out = self.run_item(54, world, DISMISS_WAIT=30)
        self.assertIsInstance(error, dt.Abort)
        self.assertIn("step 5a: Enter PIN… (or the notice itself) was clicked", str(error))
        self.assertLess(time.monotonic() - t0, 10)
        self.assertIn("left locked", out)
        # No step-5a unlock_phone (steps 1, 3 and 4's two only) and no step 6 ask.
        self.assertEqual(len([c for c in world.calls if c[:2] == ("mcp", "unlock_phone")]), 4)
        self.assertFalse([c for c in world.calls if c[0] == "ask" and "type the PIN" in c[1]])

    def test_item_54_step_5a_a_late_click_is_a_click_not_a_dismissal(self):
        """Final wave S-N1: the close his click caused is seen first and its ActionInvoked
        lands later: during the 5a unlock_phone (caught after the quiet wait) or at the tray
        read (caught before the step-6 prompt). Either way step 5a ends as a click: no step-6
        prompt, the phone said to be left locked."""
        for at in ("5a call", "tray"):
            with self.subTest(at):
                world = Fake8bWorld()
                world.late_click_at = at
                world, error, out = self.run_item(54, world)
                self.assertIsInstance(error, dt.Abort)
                self.assertIn("step 5a: Enter PIN… (or the notice itself) was clicked",
                              str(error))
                self.assertFalse([c for c in world.calls
                                  if c[0] == "ask" and "type the PIN" in c[1]])
                self.assertIn("left locked", out)
                if at == "5a call":
                    # Caught right after the quiet wait, before the tray is judged.
                    self.assertNotIn("step 5a: waiting, no notice brought back", out)

    def test_item_54_states_the_pin_entries_per_path_up_front(self):
        """Fix 1 F7: the up-front steps count his PIN entries on each path: one on a pass, one
        more per mistype, one more to unlock the Motorola when the item ends before step 6 (and
        when he clicks Enter PIN… in step 5a), and each re-run costs one more."""
        steps = " ".join(dt.STEPS["agent_unlock_pin_phone"])
        for want in ("PIN entries: a passing run takes exactly one",
                     "each mistyped PIN one more",
                     "ends before step 6",
                     "one more entry to unlock the Motorola",
                     "Enter PIN… in step 5a",
                     "Each re-run of item 54 costs one more"):
            self.assertIn(want, steps)
        self.assertIn("PIN entries", dt.STEPS["agent_unlock_pin_phone"][0])

    def test_item_54_shows_the_tray_label_unescaped(self):
        """Fix 1 F8: a phone name with `_`: the row is matched in dbusmenu's escaped form, but
        every text shown to him has the tray's own label (one `_`)."""
        world = Fake8bWorld()
        world.record["name"] = "Lantern_test phone"
        world, error, out = self.run_item(54, world)
        self.assertIsNone(error)
        asks = [c[1] for c in world.calls if c[0] == "ask"]
        self.assertTrue(any("Click 'Unlock Lantern_test phone…'" in a for a in asks), asks)
        self.assertNotIn("__", out)
        self.assertIn("tray row 'Unlock Lantern_test phone…' there", out)
        # The row missing still fails, and the message shows the tray's own label.
        world = Fake8bWorld()
        world.record["name"] = "Lantern_test phone"
        world.unlock_row = False
        _, error, _ = self.run_item(54, world)
        self.assertIn("('Unlock Lantern_test phone…') is gone", str(error))

    def test_item_54_says_the_phone_is_left_locked(self):
        world = Fake8bWorld()
        world.refuse["read_clipboard"] = {"error": "busy", "message": "m"}
        world, error, out = self.run_item(54, world)
        self.assertIn("read_clipboard", str(error))
        self.assertIn("left locked", out)
        self.assertIn(("monitor stop",), world.calls)
        self.assertIn(("mcp close",), world.calls)

    # -- Fix 1 F4: every key check of items 51-54 fails the item with its own message

    def test_each_key_check_fails_with_its_own_message(self):
        """One fake-world knob per key check (the review's removal table, and every other check
        the removal sweep found): with the knob the item fails, and the error is that check's
        own message, so removing the check fails this test. `^` marks a message that must
        start the error (it is also part of a later check's message)."""
        S = dt.SERIAL

        def opens(w):
            return w.counts.get("open_notification", 0)

        def answer(tool, n, ok, body):
            return lambda w: w.answers.__setitem__((tool, n), (ok, body))

        def knob(**kw):
            return lambda w: [setattr(w, k, v) for k, v in kw.items()]

        def focus_after(n):
            return lambda w: {"active_class": lambda: "lantern.x" if opens(w) >= n
                              else "org.kde.konsole"}
        waiting = {"serial": S, "outcome": "waiting", "detail": "no saved PIN", "note": "n"}
        unlocked = {"serial": "ZD222LMDFV", "outcome": "already_unlocked"}
        cases = [
            # 51
            (51, lambda w: w.windows.__setitem__(3, dt.COMPANION),
             "a companion window is already open (the agent would act in it)"),
            (51, answer("write_clipboard", 1, True, {"serial": S}),
             "^write_clipboard did not answer written: true"),
            (51, knob(test_screen_reset_by_open=True), "the test screen was disabled again"),
            (51, knob(companion_field=False), "the test screen's editable field: not within"),
            (51, knob(paste_lost=True), "the test screen logs the pasted text: not within"),
            (51, knob(write_lines=2), "set on the phone` 2 times, want once"),
            (51, knob(write_leaks=True), "helper log line(s) hold the written text"),
            (51, knob(write_lock_lines=["lock: agent query: locked"]),
             "^`lock: agent query: locked` came with no `lock: phone locked"),
            (51, answer("write_clipboard", 2, True, {"serial": S}),
             "with clipboard_sync = false: write_clipboard did not answer written: true"),
            (51, answer("read_clipboard", 3, True,
                        {"serial": S, "text": "Lantern test other", "sensitive": False}),
             "with clipboard_sync = false: read_clipboard did not answer the second"),
            # 52
            (52, knob(notif_package="org.example.other"),
             "the test notification is listed for 'org.example.other'"),
            (52, knob(notif_listed_twice=True),
             "entries with the test notification's title, want one"),
            (52, answer("open_notification", 1, True, {"op": "opened", "win": 7,
                                                       "reused": True}),
             "open_notification reused a window (no companion window was open)"),
            (52, focus_after(1), "the window open_notification opened took the keyboard focus"),
            (52, knob(opened_stay_listed=True),
             "the opened notification no longer listed: not within"),
            (52, answer("open_notification", 2, True, {"op": "opened", "win": 99,
                                                       "reused": False}),
             "the second open_notification answered window 99"),
            (52, knob(second_fire_display="56"), "the second notification fired on display 56"),
            (52, focus_after(2), "KWin's active window changed after the second"),
            # 53
            (53, knob(unreadable=True), "item 53: the phone's lock state is unreadable"),
            (53, answer("unlock_phone", 1, True, {"serial": S, "outcome": "already_unlocked",
                                                  "detail": "x"}),
             "call 1: unlock_phone answered 'already_unlocked' (detail 'x'), want "
             "already_unlocked alone"),
            (53, knob(unlock_lines=["lock: agent query: locked"]),
             "call 1: `lock: agent query: locked` came with no `lock: phone locked"),
            (53, knob(listed_locked=True), "call 1: list_phones lists the phone locked"),
            (53, answer("unlock_phone", 2, True, {"serial": S, "outcome": "waiting"}),
             "call 2: unlock_phone answered 'waiting'"),
            # 54
            (54, answer("unlock_phone", 1, True, waiting), "step 1: unlock_phone answered"),
            (54, answer("unlock_phone", 2, True, dict(waiting, detail="unlock failed")),
             "step 3: unlock_phone answered 'waiting' (detail 'unlock failed')"),
            (54, knob(double_notice=True), "step 3: 2 Notify"),
            (54, answer("unlock_phone", 3, True, unlocked),
             "step 4: unlock_phone call 2 answered 'already_unlocked', want waiting"),
            (54, knob(listed_locked=False), "step 3: list_phones does not list the phone locked"),
            (54, knob(renotify_unreplaced=True), "did not replace id"),
            (54, knob(router_line=True),
             "step 4: the helper logged `router: unlock requested` with no PIN typed"),
            (54, answer("read_clipboard", 1, True, {"serial": S, "text": "x",
                                                    "sensitive": False}),
             "step 5: read_clipboard on the locked phone answered its clipboard"),
            (54, answer("unlock_phone", 5, True, unlocked),
             "step 5a: unlock_phone answered 'already_unlocked', want waiting"),
            (54, knob(unlocks_by_hand_at_dismiss=True), "was unlocked by hand during step 5a"),
            (54, knob(stays_locked_after_pin=True), "deviceLocked=0: not within"),
            (54, answer("unlock_phone", 6, True, waiting),
             "step 7: unlock_phone answered 'waiting', want already_unlocked"),
            (54, answer("read_clipboard", 2, False, {"error": "busy", "message": "m"}),
             "step 7: read_clipboard after the unlock"),
        ]
        for i, (n, setup, want) in enumerate(cases):
            with self.subTest(i=i, item=n, want=want):
                world = Fake8bWorld()
                extra = setup(world)
                extra = extra if isinstance(extra, dict) else {}
                _, error, _ = self.run_item(n, world, **extra)
                self.assertIsInstance(error, dt.Fail)
                if want.startswith("^"):
                    self.assertTrue(str(error).startswith(want[1:]), str(error))
                else:
                    self.assertIn(want, str(error))

    def test_loosened_checks_fail_with_their_own_message(self):
        """Final wave S-N3: a knob per check that a loosening (not a removal) would let
        through. With the knob the item fails with that check's message; with the check
        loosened as the review did, the same run no longer fails with it."""
        S = dt.SERIAL

        def knob(**kw):
            return lambda w: [setattr(w, k, v) for k, v in kw.items()]

        def answer(tool, n, ok, body):
            return lambda w: w.answers.__setitem__((tool, n), (ok, body))
        cases = [
            (54, knob(stretch_first="clip"),
             "step 3: the lock stretch was opened by 'lock: phone locked (clip)'",
             "opened[:1] == ['lock: phone locked (agent)']",
             "'lock: phone locked (agent)' in opened"),
            (51, knob(readback_sensitive=True),
             "read_clipboard did not answer the written text with sensitive false",
             "body.get('text') == text1 and body.get('sensitive') is False",
             "body.get('text') == text1"),
            (54, answer("read_clipboard", 1, False,
                        {"error": "locked", "message": "phone locked; unlock attempted: unlocked"}),
             "want locked: phone locked; unlock attempted: waiting",
             "body.get('error') == 'locked' and str(body.get('message', '')).startswith("
             "'phone locked; unlock attempted: waiting')",
             "body.get('error') == 'locked'"),
        ]
        for n, setup, want, strict, loose in cases:
            with self.subTest(item=n, want=want):
                world = Fake8bWorld()
                setup(world)
                _, error, _ = self.run_item(n, world)
                self.assertIsInstance(error, dt.Fail)
                self.assertIn(want, str(error))
                world = Fake8bWorld()
                setup(world)
                fn = _mutated(ITEMS_8B[n], _replaced(strict, loose))
                _, error, _ = self.run_item(n, world, fn=fn)
                self.assertNotIn(want, str(error), "the loosened check still failed the item")

    # -- every 8b item

    def test_agent_items_8b_leave_nothing(self):
        import ast
        for n, name in ITEMS_8B.items():
            text, node = _method_source(name)
            tries = [t for t in ast.walk(node) if isinstance(t, ast.Try) and t.finalbody]
            self.assertEqual(len(tries), 1, name)
            fin = tries[0].finalbody
            self.assertEqual(len(fin), 1, name)
            self.assertIsInstance(fin[0], ast.With, name)
            self.assertEqual(fin[0].items[0].context_expr.func.id, "cleanup_block", name)
            body = ast.unparse(fin[0])
            self.assertIn("cleanup(ok", body, name)
            self.assertEqual("agent_window_steps(lambda: mcp, wins)" in body, n in (51, 52), name)
            self.assertEqual("test_activity(False)" in body, n in (51, 52), name)
            self.assertEqual("notif_cleanup_steps(" in body, n == 52, name)
            if n in (53, 54):
                self.assertIn("mcp.close()", body, name)
            if n == 54:
                self.assertIn("monitor.__exit__", body, name)
            # Nothing is started before the try.
            first = node.body.index(tries[0])
            for stmt in node.body[:first]:
                src = ast.unparse(stmt)
                for started in ("McpClient(", "NotifyMonitor(", "agent_open", "klipper(",
                                "test_notify(", "test_activity("):
                    self.assertNotIn(started, src, f"{name} starts something before its try")
        # The final cleanup is the backstop for 51's and 52's test screen and windows.
        final, _ = _method_source("final_cleanup")
        for name in ("agent_clipboard", "agent_notifications"):
            self.assertIn(f'"{name}"', final)
        # Each step guarded: a failing window close skips neither lantern mcp's stop nor the
        # cancels nor the test screen.
        world = Fake8bWorld()
        world.refuse["close_window"] = {"error": "not_connected", "message": "gone"}
        world, error, out = self.run_item(52, world)
        self.assertIn(f"cleanup failed: close new {dt.COMPANION} windows", out)
        self.assertIn(("mcp close",), world.calls)
        self.assertEqual(world.calls[-1], ("test screen", False))
        self.assertEqual(world.notifs, {})
        world = Fake8bWorld()
        world.refuse["close_window"] = {"error": "not_connected", "message": "gone"}
        world, error, out = self.run_item(51, world)
        self.assertEqual(world.calls[-1], ("test screen", False))
        self.assertEqual(world.pc, Fake8bWorld.PC)



# --- Window audio: items 55-60 (Task 6) -------------------------------------------------------

ITEMS_AUDIO = {55: "window_sound_reaches_the_pc", 56: "window_microphone_only_while_recording",
               57: "window_audio_settings_off", 58: "agent_window_gets_no_audio",
               59: "helper_kill_leaves_no_audio_rule", 60: "audio_rule_limit_is_reported"}


def _tone_bytes(hz, amp=1600, seconds=1.0, rate=48000):
    """s16le stereo bytes of a sine (left = right), as the test sink's FIFO carries it."""
    import array
    import math
    n = int(rate * seconds)
    a = array.array("h")
    for k in range(n):
        s = int(round(math.sin(2 * math.pi * hz * k / rate) * amp))
        a.extend((s, s))
    if sys.byteorder == "big":
        a.byteswap()
    return a.tobytes()


class FakeAudioWorld:
    """Items 55-60 against fakes: the phone (its windows' audio rules, the test app's tone and
    its log lines, the helper, dumpsys audio, the settings table), lanternd (status, its pw-cat
    children, settings.toml read live), the PC graph (`pw-link -l`), the rig (FakeRig: the test
    sink's last second), `lantern mcp` for item 58. By default every item passes; `calls`
    records every outside effect in order. Time is the test app's: each logcat read moves the
    running tone on by one second."""

    BASE_MIXES = 4  # other audio policies on the phone

    def __init__(self):
        self.calls = []
        self.notes = []
        d = Path(tempfile.mkdtemp(dir=SCRATCH))
        self.settings = d / "settings.toml"
        self.settings.write_text("screen_off = true\n")
        self.state_path = d / "state.json"
        self.windows = {}  # win -> {"pkg", "agent", "sound", "mic", "rule"}
        self.next_win = 1
        self.cap = None
        self.tone = None
        self.lines = []
        self.helper_pids = [4242]
        self.keys = {"global mode_ringer": "2", "system volume_music_speaker": "9",
                     "system volume_voice_earpiece": "4", "Actual mode": "MODE_NORMAL"}
        self.mixes_unreadable = False
        # Knobs that make one check fail.
        self.capture_for_agent = False  # lanternd records for an agent's window (58)
        self.monitor_link = False  # the mic node is fed from a monitor port (56)
        self.sink_hz = None  # what the test sink carries instead of the app's tone
        self.keys_after_kill = None
        self.capture_survives_mic_off = False
        self.fail_at = None  # an adb call whose text holds this raises Fail
        # G1: lanternd's own seams, and where its children are targeted and linked.
        self.seams = {dt.SINK_SEAM: dt.TEST_SINK, dt.SOURCE_SEAM: dt.TEST_SOURCE}
        self.player_target = dt.TEST_SINK
        self.mic_links = True  # N1: False = the capture runs but pw-link shows no link yet
        self.extra_mixes = 0
        # G2 (M1): one knob per judgement of items 55-60.
        self.extra_children = []  # pw-cat lines lanternd runs besides the windows' own
        self.extra_playback = False  # 55: a second player while the tone plays
        self.stray_record = False  # 56: a capture of the window before its app records
        self.echo = "off"  # 56: status echo while recording
        self.rec_share = "0.998"  # 56: the app's share of the feed
        self.play_dev_rule = 25  # the app's routed device under a rule
        self.dev_off = 2  # the app's routed device without one (57: 25 = wrongly on the submix)
        self.keys_during = {}  # 55: settings read while the tone plays
        self.off_rule_until_tone = False  # 57: a rule for an off window until a tone starts
        self.agent_extra = False  # 58: an agent's window gets rules anyway
        self.rules_survive_kill = False  # 59
        self.children_survive_kill = False  # 59
        self.cap_ignored = False  # 60: the helper ignores the cap
        self.limited_rule = False  # 60: the limited window gets rules anyway
        self.late_mixes = 0  # M5: rules that appear once an off window's app starts playing
        self.sound_link = "lantern-test-sink:playback_FL"
        self.mic_target = dt.TEST_SOURCE

    # -- the phone
    def mixes(self):
        if self.mixes_unreadable:
            return None
        ws = list(self.windows.values())
        return (self.BASE_MIXES + 2 * sum(1 for w in ws if w["rule"]) + self.extra_mixes
                + 2 * sum(1 for w in ws if self.off_rule_until_tone and self.tone is None
                          and not w["agent"] and w["sound"]["state"] == "off")
                + 2 * sum(1 for w in ws if self.agent_extra and w["agent"])
                + 2 * sum(1 for w in ws if self.limited_rule and w.get("limited")))

    def setting(self, key):
        text = self.settings.read_text() if self.settings.exists() else ""
        return not re.search(rf"(?m)^\s*{key}\s*=\s*false\b", text)

    def open(self, pkg, agent=False):
        win = self.next_win
        self.next_win += 1
        w = {"pkg": pkg, "agent": agent, "rule": False}
        if agent:
            w["sound"] = w["mic"] = {"state": "off", "msg": dt.AGENT_AUDIO_MSG}
        elif not self.setting("app_sound") or not self.setting("pc_microphone"):
            w["sound"] = w["mic"] = {"state": "off", "msg": dt.SOUND_OFF_MSG}
        elif not self.cap_ignored and self.cap is not None and sum(
                1 for x in self.windows.values() if x["rule"]) >= self.cap:
            w["sound"] = w["mic"] = {"state": "unavailable", "msg": dt.LIMIT_MSG}
            w["limited"] = True
        else:
            w["sound"] = w["mic"] = {"state": "on"}
            w["rule"] = True
        self.windows[win] = w
        self.calls.append(("open", pkg, "agent" if agent else "his"))
        return win

    def close(self, win):
        self.windows.pop(win, None)
        self.calls.append(("close", win))

    def adb(self, *args, timeout=20, serial=None):
        text = " ".join(map(str, args))
        self.calls.append(("adb",) + tuple(map(str, args)))
        if self.fail_at and self.fail_at in text:
            raise dt.Fail(f"adb {self.fail_at} failed")
        if args[:3] == ("shell", "am", "start-foreground-service"):
            ex = dict(zip(args[6::3], args[7::3]))  # --ei/--es key value triples
            self.tone = {"pkg": args[4].split("/")[0], "tag": ex["tag"], "p": 0,
                         **{k: int(v) for k, v in ex.items() if k != "tag"}}
            if any(w["pkg"] == self.tone["pkg"] and w["sound"]["state"] == "off"
                   for w in self.windows.values()):
                self.extra_mixes += self.late_mixes
            return "Starting service"
        if args[:3] == ("shell", "am", "force-stop"):
            if self.tone and self.tone["pkg"] == args[3]:
                self.tone = None
            return ""
        if args[:3] == ("shell", "kill", "-9"):
            self.helper_pids = []
            for w in self.windows.values():
                w["rule"] = False
            self.windows.clear()
            if self.keys_after_kill:
                self.keys.update(self.keys_after_kill)
            if self.rules_survive_kill:
                self.extra_mixes += 2
            if self.children_survive_kill:
                self.extra_children.append(
                    '301 /usr/bin/pw-cat --playback --target lantern-test-sink -P '
                    '{ node.name="lantern-sound-1" } -')
            return ""
        return ""

    def window_rule(self, pkg):
        return next((w for w in self.windows.values() if w["pkg"] == pkg and w["rule"]), None)

    def logcat(self, since, tags, serial=None):
        t = self.tone
        if t is not None and t["p"] <= t["secs"]:
            sec = t["p"]
            w = self.window_rule(t["pkg"])
            dev = self.play_dev_rule if w else self.dev_off
            if sec < t["secs"]:
                if t.get("play_hz", 0) > 0:
                    self.lines.append(f"event=play tag={t['tag']} sec={sec} dev={dev}")
                if t.get("rec_src", -1) >= 0:
                    fed = w is not None and self.captures(w_only=True)
                    share = self.rec_share if fed else "0.000"
                    self.lines.append(f"event=rec tag={t['tag']} sec={sec} rms=5600 "
                                      f"share={share} dev={dev}")
            else:
                self.lines.append(f"event=done tag={t['tag']}")
            t["p"] += 1
        return [(0, m) for m in self.lines]

    # -- lanternd
    def status(self):
        return {"state": "ready", "serial": dt.SERIAL, "helper": "h", "windows": [
            {"id": win, "pkg": w["pkg"], "user": 0, "phone": dt.SERIAL,
             "audio": dict({"sound": dict(w["sound"]), "mic": dict(w["mic"])},
                           **({"recording": True, "echo": self.echo}
                              if self.recording(win) else {}))}
            for win, w in self.windows.items()]}

    def tone_running(self, pkg):
        t = self.tone
        return t is not None and t["pkg"] == pkg and t["p"] <= t["secs"]

    def recording(self, win):
        w = self.windows.get(win)
        t = self.tone
        if not w or not self.tone_running(w["pkg"]) or t.get("rec_src", -1) < 0:
            return False
        if w["agent"]:
            return self.capture_for_agent and any(
                l.startswith("event=rec") for l in self.lines)
        if not self.setting("pc_microphone") and not self.capture_survives_mic_off:
            if w["mic"]["state"] == "on":
                w["mic"] = {"state": "off", "msg": dt.MIC_SETTING_OFF}
            return False
        return w["rule"]

    def captures(self, w_only=False):
        return any(self.recording(win) for win in self.windows)

    def children(self):
        self.calls.append(("pgrep",))
        out = []
        for win, w in self.windows.items():
            if w["rule"] and self.tone and self.tone["pkg"] == w["pkg"] \
                    and self.tone.get("play_hz", 0) > 0:
                target = f"--target {self.player_target} " if self.player_target else ""
                out.append(f"{100 + win} /usr/bin/pw-cat --playback --raw {target}"
                           f"-P {{ node.name=\"lantern-sound-{win}\" }} -")
            if self.recording(win):
                target = f"--target {self.mic_target} " if self.mic_target else ""
                out.append(f"{200 + win} /usr/bin/pw-cat --record --raw {target}"
                           f"-P {{ node.name=\"lantern-mic-{win}\" }} -")
            if self.stray_record and self.tone is None:
                out.append(f"{250 + win} /usr/bin/pw-cat --record --raw --target "
                           f"lantern-test-source -P {{ node.name=\"lantern-mic-{win}\" }} -")
        if self.extra_playback and self.windows and self.tone and self.tone.get("amp", 0) > dt.ROUTE_AMP:
            out.append('399 /usr/bin/pw-cat --playback --raw --target lantern-test-sink -P '
                       '{ node.name="lantern-sound-99" } -')
        out += self.extra_children
        return out

    def links(self):
        mics = [win for win in self.windows if self.recording(win)]
        out = ["alsa_output.pci-0000_00_1f.3.analog-stereo:monitor_FL"]
        for line in self.children():
            m = re.search(r'--playback .*node.name="lantern-sound-(\d+)"', line)
            if m:
                out += [f"lantern-sound-{m.group(1)}:output_FL", f"  |-> {self.sound_link}"]
        for win in mics:
            src = ("alsa_output.pci-0000_00_1f.3.analog-stereo:monitor_FL" if self.monitor_link
                   else "lantern-test-source:capture_FL")
            out += [f"lantern-mic-{win}:input_FL"] + ([f"  |<- {src}"] if self.mic_links else [])
        return "\n".join(out) + "\n"

    def sink_last_second(self):
        t = self.tone
        hz = self.sink_hz
        if hz is None and t and t.get("play_hz", 0) > 0 and t.get("amp", 0) > dt.ROUTE_AMP \
                and self.window_rule(t["pkg"]):
            hz = t["play_hz"]
        return _tone_bytes(hz) if hz else bytes(192000)

    # -- patches
    def patches(self, **over):
        world = self

        class FakeReader:
            def clear(self):
                world.calls.append(("sink clear",))

            def last_second(self):
                return world.sink_last_second()

        class FakeRig:
            def __init__(self, item, cap=None, apps=(dt.TEST_APP,)):
                self.item, self.cap, self.apps = item, cap, tuple(apps)
                self.reader = FakeReader()

            def __enter__(self):
                world.calls.append(("rig enter", self.item, self.cap, self.apps))
                self.saved_settings = (world.settings.read_bytes()
                                       if world.settings.exists() else None)
                world.cap = self.cap
                return self

            def __exit__(self, *exc):
                world.calls.append(("rig exit", self.item))
                world.cap = None
                return False

        class FakeWindow:
            def __init__(self, pkg, tag, debug_input=None, phone=None):
                world.calls.append(("lantern open", phone, pkg))
                self.pkg, self.win = pkg, world.open(pkg)
                self.alive = True

            def find(self, event, after=None):
                return [(0.0, {"phone_display": "9"})] if event == "opened" else []

            def kill(self):
                if self.alive:
                    self.alive = False
                    world.close(self.win)

        class Mcp:
            def __init__(self, tag):
                world.calls.append(("mcp start", tag))

            def start(self):
                pass

            def call(self, name, timeout=None, **args):
                world.calls.append(("mcp", name))
                if name == "open_app":
                    return True, {"win": world.open(args["package"], agent=True),
                                  "reused": False}
                if name == "list_windows":
                    return True, {"windows": [{"win": w, "serial": dt.SERIAL, "pkg": x["pkg"]}
                                              for w, x in world.windows.items()]}
                if name == "close_window":
                    world.close(args["window"])
                    return True, {"win": args["window"]}
                return False, {"error": "unknown", "message": name}

            def close(self):
                world.calls.append(("mcp close",))

        base = dict(
            AudioRig=FakeRig, Window=FakeWindow, McpClient=Mcp, adb=self.adb,
            status=self.status, pw_cat_children=self.children, pw_links=self.links,
            lanternd_seams=lambda: dict(world.seams) if world.seams is not None else None,
            helper_main_pids=lambda serial=None: list(world.helper_pids),
            audio_mixes=lambda serial=None: world.mixes(),
            audio_keys=lambda serial=None: dict(
                world.keys, **(world.keys_during if world.tone and world.tone.get("amp", 0) > dt.ROUTE_AMP
                               else {})),
            logcat_since=self.logcat, phone_now=lambda serial=None: 0,
            settle=lambda *a, **k: {}, wait_ready=lambda *a, **k: (world.status(), 0.0),
            settings_file=lambda: world.settings, suite_state_file=lambda: world.state_path,
            lanternd_pid=lambda: "1000", proc_cmdlines=lambda: {},
            wait_until=_fast_wait, SETTINGS_APPLY=0, note=self.notes.append)
        base.update(over)
        return patched(dt, **base)

    def run(self, n, **over):
        """Runs item `n`; returns the exception it ended with (None: passed)."""
        suite = dt.Suite.__new__(dt.Suite)
        with self.patches(**over):
            try:
                getattr(suite, ITEMS_AUDIO[n])()
            except Exception as e:  # noqa: BLE001 - the item's own ending
                return e
        return None


class FakeRigWorld:
    """The real AudioRig against fakes: adb, pactl (load-module prints the next id; `list short
    modules` lists the loaded ones and one of his), the defaults, manager_env (records enter and
    exit), the FIFO threads (records start and stop), the runtime dir in scratch, settings.toml."""

    HIS_MODULE = "536870913\tmodule-pipe-sink\tsink_name=his-own-pipe file=/tmp/x\t"

    def __init__(self):
        self.calls = []
        self.locked = False
        self.mode = "MODE_NORMAL"
        self.pactl_ok = True
        self.attached = "device"
        self.defaults = ["alsa_output.his-sink", "alsa_input.his-source"]
        self.switch_default_on_load = False
        self.modules = {}  # id -> args
        self.next_id = 41
        self.fail_step = None  # a pactl/adb call whose text holds this raises
        d = Path(tempfile.mkdtemp(dir=SCRATCH))
        self.run_dir = d / "run"
        self.run_dir.mkdir()
        self.settings = d / "settings.toml"
        self.settings.write_text("screen_off = true\n")
        self.apks = {}
        for pkg in (dt.TEST_APP, dt.TEST_APP_B):
            apk = d / f"{pkg}.apk"
            apk.write_bytes(b"PK")
            self.apks[pkg] = apk
        self.installed = set()
        self.seams = {}  # lanternd's own audio seams (None: lanternd not running)
        self.cap_file = False
        self.fail_after = None  # an adb call holding this takes effect, then raises (timeout)
        self.env_enter_raises = False  # a signal right after the seams were set

    def adb(self, *args, timeout=20, serial=None):
        args = tuple(map(str, args))
        self.calls.append(("adb",) + args)
        text = " ".join(args)
        if self.fail_step and self.fail_step in text:
            raise dt.Fail(f"{self.fail_step} failed")
        if args[0] == "install":
            self.installed.add(next(p for p, a in self.apks.items() if str(a) == args[-1]))
        if "echo 1 > /data/local/tmp/lantern-test-audio-cap" in text:
            self.cap_file = True
        if args[:4] == ("shell", "rm", "-f", dt.AUDIO_CAP_FILE):
            self.cap_file = False
        if self.fail_after and self.fail_after in text:
            raise dt.Fail(f"adb {self.fail_after}: TimeoutExpired")
        if args[0] == "uninstall":
            self.installed.discard(args[1])
            return "Success\n"
        if args[:3] == ("shell", "pm", "list"):
            return "".join(f"package:{p}\n" for p in sorted(self.installed) if args[-1] in p)
        if args[0] == "shell" and "lantern-test-audio-cap" in text and "[ -e" in text:
            was, self.cap_file = self.cap_file, False
            return "removed\n" if was else ""
        return ""

    def pactl(self, *args, timeout=10):
        args = tuple(map(str, args))
        self.calls.append(("pactl",) + args)
        text = " ".join(args)
        if self.fail_step and self.fail_step in text:
            raise dt.Fail(f"pactl {args[0]} -> 1")
        if not self.pactl_ok:
            raise dt.Fail(f"pactl {args[0]}: FileNotFoundError")
        if args[0] == "get-default-sink":
            return self.defaults[0] + "\n"
        if args[0] == "get-default-source":
            return self.defaults[1] + "\n"
        if args[0] == "load-module":
            mid = self.next_id
            self.next_id += 1
            self.modules[mid] = " ".join(args[2:])
            if self.switch_default_on_load:  # another program's output became the default
                self.defaults[0] = "alsa_output.another"
            return f"{mid}\n"
        if args[0] == "unload-module":
            self.modules.pop(int(args[1]), None)
            return ""
        if args[:3] == ("list", "short", "modules"):
            mods = "".join(f"{i}\t{'module-pipe-sink' if 'sink' in a else 'module-pipe-source'}"
                           f"\t{a}\t\n" for i, a in self.modules.items())
            return self.HIS_MODULE + "\n" + mods
        if args[0] in ("set-default-sink", "set-default-source"):
            self.defaults[0 if args[0].endswith("sink") else 1] = args[1]
            return ""
        return ""

    def patches(self, **over):
        world = self

        class Env:
            def __init__(self, set={}, unset=[]):
                world.calls.append(("env enter", tuple(sorted(set.items()))))
                self.values = dict(set)

            def __enter__(self):
                world.seams = dict(self.values)
                if world.env_enter_raises:
                    raise KeyboardInterrupt("signal 15")
                return self

            def __exit__(self, *exc):
                world.calls.append(("env exit",))
                if world.fail_step == "env exit":
                    raise dt.Fail("restart failed")  # lanternd still runs with the seams
                world.seams = {}
                return False

        class Thread:
            def __init__(self, path):
                self.name = Path(path).name

            def start(self):
                world.calls.append(("thread start", self.name))

            def stop(self):
                world.calls.append(("thread stop", self.name))
                if world.fail_step == "thread stop":
                    raise RuntimeError("stuck")

        base = dict(adb=self.adb, pactl=self.pactl, manager_env=Env, SinkReader=Thread,
                    SourceFeeder=Thread, real_runtime_dir=lambda: world.run_dir,
                    adb_state=lambda serial=None: world.attached,
                    device_locked=lambda serial=None: world.locked,
                    audio_mode=lambda serial=None: world.mode,
                    pactl_answers=lambda: world.pactl_ok,
                    settings_file=lambda: world.settings, TEST_APKS=dict(self.apks),
                    lanternd_seams=lambda: world.seams, note=lambda m: None)
        base.update(over)
        return patched(dt, **base)

    def effects(self):
        """The calls that change something (every one but the reads)."""
        reads = ("get-default-sink", "get-default-source", "list", "info")
        return [c for c in self.calls
                if not (c[0] == "pactl" and c[1] in reads)
                and not (c[0] == "adb" and c[1:4] == ("shell", "pm", "list"))]


class AudioItemsTests(unittest.TestCase):
    # -- registration, S2, S4

    def test_items_55_to_60_are_numbered(self):
        """A12: the six items are 55-60 by name; 60 items in all; 58 acts as an agent."""
        for n, name in ITEMS_AUDIO.items():
            self.assertEqual(dt.ITEMS.index(name) + 1, n, name)
            self.assertTrue(callable(getattr(dt.Suite, name)), name)
            for group in (dt.MANUAL, dt.PAIR, dt.EXPLICIT, dt.STEPS):
                self.assertNotIn(name, group, name)
            self.assertIn(name, dt.default_items(manual=False, pair=False))
            self.assertIn(name, dt.AUDIO_ITEMS)
        self.assertEqual(len(dt.ITEMS), 60)
        self.assertEqual(dt.AUDIO_ITEMS, set(ITEMS_AUDIO.values()))
        self.assertIn("agent_window_gets_no_audio", dt.AGENT_ITEMS)
        self.assertEqual(dt.chosen_items(["55", "60"]),
                         ["window_sound_reaches_the_pc", "audio_rule_limit_is_reported"])
        doc = dt.__doc__
        for n, name in ITEMS_AUDIO.items():
            # Every number written beside the name is its own (never the plan's 57-62).
            self.assertEqual(set(re.findall(rf"\b(\d+) {name}\b", doc)), {str(n)}, name)
        self.assertIn("Items (60; 43 automatic", doc)
        self.assertIn("`43/43 PASS`", doc)
        self.assertEqual(dt.TEST_APP, "dev.lantern.test.audio")
        self.assertEqual(dt.TEST_APP_B, "dev.lantern.test.audio.b")
        self.assertEqual(dt.AUDIO_KEYS, (("global", "mode_ringer"),
                                         ("system", "volume_music_speaker"),
                                         ("system", "volume_voice_earpiece")))

    def test_help_lists_items_55_to_60(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out), mock.patch.object(sys, "argv",
                                                                ["device_test.py", "--help"]):
            with self.assertRaises(SystemExit):
                dt.main()
        for n, name in ITEMS_AUDIO.items():
            self.assertIn(f"{n} {name}", out.getvalue())

    def test_audio_seams_are_test_seams(self):
        self.assertIn("LANTERN_DEBUG_AUDIO_SINK", dt.TEST_SEAMS)
        self.assertIn("LANTERN_DEBUG_AUDIO_SOURCE", dt.TEST_SEAMS)
        self.assertEqual(dt.TEST_SEAMS[0], dt.ANY_SENDER)
        # A leftover seam is never a restore target (manager_env) and the preflight drops it.
        calls = []

        def systemctl(*args, check_rc=True):
            calls.append(args)
            return ""
        env = {"LANTERN_SERIAL": dt.SERIAL, "LANTERN_DEBUG_AUDIO_SINK": "x"}
        with patched(dt, systemd_env=lambda: dict(env), systemctl=systemctl), \
                contextlib.redirect_stdout(io.StringIO()):
            with dt.manager_env(set={"LANTERN_DEBUG_AUDIO_SINK": dt.TEST_SINK}):
                pass
        exit_calls = calls[calls.index(("restart", dt.UNIT)) + 1:]
        self.assertIn(("unset-environment", "LANTERN_DEBUG_AUDIO_SINK"), exit_calls)
        calls.clear()
        with patched(dt, systemd_env=lambda: dict(env), systemctl=systemctl), \
                contextlib.redirect_stdout(io.StringIO()) as out:
            dt.preflight()
        self.assertEqual(calls, [("unset-environment", "LANTERN_DEBUG_AUDIO_SINK"),
                                 ("restart", dt.UNIT)])
        self.assertIn("WARNING", out.getvalue())

    def test_tone_share(self):
        """S2: Goertzel power over energy on the mono mix, as ToneMath.share."""
        self.assertGreaterEqual(dt.tone_share(_tone_bytes(1000), 1000), 0.999)
        self.assertGreaterEqual(dt.tone_share(_tone_bytes(440, 8000), 440), 0.999)
        self.assertLessEqual(dt.tone_share(_tone_bytes(440), 1000), 0.01)
        self.assertEqual(dt.tone_share(bytes(192000), 1000), 0.0)
        self.assertEqual(dt.tone_share(b"", 1000), 0.0)
        # The mono mix: a tone on the left only is still that tone.
        import array
        a = array.array("h", _tone_bytes(1000))
        for k in range(1, len(a), 2):
            a[k] = 0
        self.assertGreaterEqual(dt.tone_share(a.tobytes(), 1000), 0.999)
        src = (HERE / "device_test.py").read_text()
        self.assertNotRegex(src, r"(?m)^\s*(import|from)\s+audio_leak")

    def test_refused_is_never_a_pass(self):
        """S4: Refused is a CannotJudge reported as `SKIP … (REFUSED: <why>)`, never PASS."""
        self.assertTrue(issubclass(dt.Refused, dt.CannotJudge))

        def refuses():
            raise dt.Refused("item 55: the phone is locked")
        ok, why = dt.run_item(refuses)
        self.assertIsNone(ok)
        self.assertEqual(why, " (REFUSED: item 55: the phone is locked)")
        self.assertFalse(bool(ok), "counted as a pass")

        def cannot():
            raise dt.CannotJudge("x")
        self.assertEqual(dt.run_item(cannot), (None, " (cannot judge: x)"))
        self.assertEqual(dt.run_item(lambda: None), (True, ""))

        def fails():
            raise dt.Fail("y")
        self.assertEqual(dt.run_item(fails), (False, ": Fail: y"))
        src, _ = _method_source("main")
        self.assertIn("run_item(", src)

    # -- the rig

    def test_rig_refuses_before_changing_anything(self):
        for what, setup in (
                ("absent", lambda w: setattr(w, "attached", None)),
                ("locked", lambda w: setattr(w, "locked", True)),
                ("lock unreadable", lambda w: setattr(w, "locked", None)),
                ("in a call", lambda w: setattr(w, "mode", "MODE_IN_COMMUNICATION")),
                ("mode unreadable", lambda w: setattr(w, "mode", None)),
                ("pactl missing", lambda w: setattr(w, "pactl_ok", False)),
                ("apk missing", lambda w: w.apks[dt.TEST_APP].unlink()),
                ("sound off", lambda w: w.settings.write_text("app_sound = false\n")),
                ("mic off", lambda w: w.settings.write_text("pc_microphone=false\n"))):
            with self.subTest(what):
                world = FakeRigWorld()
                setup(world)
                with world.patches(), self.assertRaises(dt.Refused) as cm:
                    with dt.AudioRig(55):
                        self.fail("the rig started")
                self.assertIn("item 55", str(cm.exception))
                self.assertEqual(world.effects(), [], f"{what}: a refusal changed something")
                self.assertFalse([c for c in world.calls if "load-module" in c])
                self.assertEqual(list(world.run_dir.iterdir()), [])

    def test_rig_sets_up_and_ends_as_found(self):
        world = FakeRigWorld()
        world.settings.write_text("screen_off = true\n")
        with world.patches():
            with dt.AudioRig(60, cap=1, apps=(dt.TEST_APP, dt.TEST_APP_B)) as rig:
                d = world.run_dir / "lantern-test-audio"
                self.assertEqual(d.stat().st_mode & 0o777, 0o700)
                import stat as _stat
                for f in ("sink.fifo", "source.fifo"):
                    self.assertTrue(_stat.S_ISFIFO((d / f).stat().st_mode), f)
                self.assertEqual(sorted(world.installed), [dt.TEST_APP, dt.TEST_APP_B])
                world.settings.write_text("app_sound = false\n")  # an item's edit
                self.assertEqual(rig.modules, [41, 42])
        loads = [c for c in world.calls if c[:2] == ("pactl", "load-module")]
        self.assertEqual(loads, [
            ("pactl", "load-module", "module-pipe-sink", "sink_name=lantern-test-sink",
             f"file={d}/sink.fifo", "format=s16le", "rate=48000", "channels=2"),
            ("pactl", "load-module", "module-pipe-source", "source_name=lantern-test-source",
             f"file={d}/source.fifo", "format=s16le", "rate=48000", "channels=2")])
        self.assertIn(("env enter", (("LANTERN_DEBUG_AUDIO_SINK", "lantern-test-sink"),
                                     ("LANTERN_DEBUG_AUDIO_SOURCE", "lantern-test-source"))),
                      world.calls)
        self.assertIn(("adb", "shell", "echo 1 > /data/local/tmp/lantern-test-audio-cap"),
                      world.calls)
        cap = world.calls.index(("adb", "shell", "echo 1 > /data/local/tmp/lantern-test-audio-cap"))
        env = next(i for i, c in enumerate(world.calls) if c[0] == "env enter")
        self.assertLess(cap, env, "the cap is written before lanternd's restart")
        for pkg in (dt.TEST_APP, dt.TEST_APP_B):
            self.assertIn(("adb", "shell", "pm", "grant", pkg, "android.permission.RECORD_AUDIO"),
                          world.calls)
        # Ends as found: modules, apps, cap, settings, FIFO dir, threads, environment.
        self.assertEqual(world.modules, {})
        self.assertEqual(world.installed, set())
        self.assertIn(("adb", "shell", "rm", "-f", "/data/local/tmp/lantern-test-audio-cap"),
                      world.calls)
        self.assertEqual(world.settings.read_text(), "screen_off = true\n")
        self.assertFalse(d.exists())
        self.assertIn(("thread stop", "sink.fifo"), world.calls)
        self.assertIn(("thread stop", "source.fifo"), world.calls)
        self.assertIn(("env exit",), world.calls)
        # Settings and the cap are back before lanternd restarts without the seams.
        rm = world.calls.index(("adb", "shell", "rm", "-f",
                                "/data/local/tmp/lantern-test-audio-cap"))
        self.assertLess(rm, world.calls.index(("env exit",)))

    def test_rig_unloads_only_its_own_modules(self):
        world = FakeRigWorld()
        world.modules[7] = "sink_name=his-pipe file=/tmp/his"
        world.next_id = 512
        with world.patches():
            with dt.AudioRig(55):
                pass
        unloads = [c for c in world.calls if c[:2] == ("pactl", "unload-module")]
        self.assertEqual(unloads, [("pactl", "unload-module", "512"),
                                   ("pactl", "unload-module", "513")])
        self.assertEqual(world.modules, {7: "sink_name=his-pipe file=/tmp/his"})
        # A module id the output did not print is never made up.
        self.assertEqual(dt.module_id("17\n"), 17)
        for bad in ("", "Failure: x", "17 18"):
            with self.assertRaises(dt.Fail):
                dt.module_id(bad)

    def test_rig_puts_back_a_changed_default(self):
        world = FakeRigWorld()
        world.switch_default_on_load = True
        with world.patches(), self.assertRaises(dt.Fail) as cm:
            with dt.AudioRig(55):
                self.fail("the rig went on with his default changed")
        self.assertIn("default", str(cm.exception))
        self.assertEqual(world.defaults, ["alsa_output.his-sink", "alsa_input.his-source"])
        self.assertIn(("pactl", "set-default-sink", "alsa_output.his-sink"), world.calls)
        self.assertEqual(world.modules, {})
        self.assertFalse([c for c in world.calls if c[0] == "env enter"],
                         "lanternd was restarted with the seams anyway")
        # At the end, a default that names a test node is put back (and only then).
        world = FakeRigWorld()
        with world.patches():
            with dt.AudioRig(55):
                world.defaults[1] = dt.TEST_SOURCE
        self.assertIn(("pactl", "set-default-source", "alsa_input.his-source"), world.calls)
        self.assertNotIn(("pactl", "set-default-sink", "alsa_output.his-sink"), world.calls)

    EXIT_STEPS = ["stop the test apps", "restore settings.toml", "remove the cap file",
                  "put back lanternd's environment", "stop the sink reader and the source feeder",
                  "put back the default sink and source", "unload the test sink and source",
                  "uninstall the test apps", "remove the FIFO directory"]

    def test_rig_cleanup_survives_each_failing_step(self):
        steps = {"stop the test apps": "force-stop", "restore settings.toml": "settings",
                 "remove the cap file": "rm -f", "put back lanternd's environment": "env exit",
                 "stop the sink reader and the source feeder": "thread stop",
                 "put back the default sink and source": "get-default-sink",
                 "unload the test sink and source": "unload-module",
                 "uninstall the test apps": "uninstall",
                 "remove the FIFO directory": "rmtree"}
        self.assertEqual(list(steps), self.EXIT_STEPS)
        for label, trigger in steps.items():
            with self.subTest(label):
                world = FakeRigWorld()
                over = {}
                if trigger == "rmtree":
                    over["shutil"] = types.SimpleNamespace(
                        rmtree=lambda *a, **k: (_ for _ in ()).throw(OSError("busy")))
                out = io.StringIO()
                with world.patches(note=out.write, **over):
                    rig = dt.AudioRig(55, cap=1)
                    rig.__enter__()
                    if trigger == "settings":  # its write fails: a directory that is gone
                        world.settings.write_text("app_sound = false\n")
                        rig.settings_path = world.run_dir / "gone" / "settings.toml"
                    world.fail_step = trigger
                    with self.assertRaises(dt.Fail) as cm:
                        rig.__exit__(None, None, None)
                self.assertIn(label, str(cm.exception))
                ran = {c for c in world.calls}
                # Every other step still ran.
                if label != "stop the test apps":
                    self.assertIn(("adb", "shell", "am", "force-stop", dt.TEST_APP), ran)
                if label != "put back lanternd's environment":
                    self.assertIn(("env exit",), ran)
                if label == "put back lanternd's environment":
                    # M2: lanternd still on the seams: the modules stay, and the line says so.
                    self.assertEqual(sorted(world.modules), [41, 42])
                    self.assertFalse([c for c in world.calls if c[:2] == ("pactl",
                                                                          "unload-module")])
                    self.assertIn("left lantern-test-sink/lantern-test-source loaded",
                                  str(cm.exception))
                    self.assertIn("pactl unload-module", str(cm.exception))
                elif label != "unload the test sink and source":
                    self.assertEqual(world.modules, {})
                if label != "uninstall the test apps":
                    self.assertEqual(world.installed, set())
                if label != "remove the cap file":
                    self.assertIn(("adb", "shell", "rm", "-f",
                                   "/data/local/tmp/lantern-test-audio-cap"), ran)
                if label != "stop the sink reader and the source feeder":
                    self.assertIn(("thread stop", "source.fifo"), ran)
                if label != "remove the FIFO directory":
                    self.assertFalse((world.run_dir / "lantern-test-audio").exists())
        # The steps are in that order and inside one cleanup block.
        src, node = _method_source("exit_steps")
        labels = re.findall(r'\(\s*"([^"]+)"', src)
        self.assertEqual(labels, self.EXIT_STEPS)

    def test_rig_cleanup_holds_a_sigterm(self):
        import signal
        world = FakeRigWorld()
        done = []

        def on_force_stop(*args, **kw):
            done.append(args)
            if args[:3] == ("shell", "am", "force-stop"):
                os.kill(os.getpid(), signal.SIGTERM)
            return world.adb(*args, **kw)
        with suite_process():
            sys.stdout = io.StringIO()
            dt.install_signal_handlers()
            with world.patches():
                rig = dt.AudioRig(55)
                rig.__enter__()
                with patched(dt, adb=on_force_stop):
                    with self.assertRaises(KeyboardInterrupt):
                        rig.__exit__(None, None, None)
        self.assertEqual(world.modules, {})
        self.assertEqual(world.installed, set())
        self.assertIn(("env exit",), world.calls)
        self.assertFalse((world.run_dir / "lantern-test-audio").exists())

    def test_rig_failing_setup_undoes_what_it_did(self):
        world = FakeRigWorld()
        world.fail_step = "module-pipe-source"
        with world.patches(), self.assertRaises(dt.Fail):
            with dt.AudioRig(55):
                self.fail("the rig went on")
        self.assertEqual(world.modules, {})
        self.assertEqual(world.installed, set())
        self.assertFalse((world.run_dir / "lantern-test-audio").exists())
        self.assertFalse([c for c in world.calls if c[0] == "env enter"])

    def test_companion_is_never_granted_audio(self):
        world = FakeRigWorld()
        with world.patches():
            with dt.AudioRig(60, cap=1, apps=(dt.TEST_APP, dt.TEST_APP_B)):
                pass
        grants = [c for c in world.calls if c[:4] == ("adb", "shell", "pm", "grant")]
        self.assertEqual([g[4] for g in grants], [dt.TEST_APP, dt.TEST_APP_B])
        src = (HERE / "device_test.py").read_text()
        start = src.index("# --- Window audio")
        part = src[start:src.index("\nclass Suite")]
        self.assertNotRegex(part, r"pm\W+grant[^\n]*COMPANION")
        with world.patches(), self.assertRaises(dt.Fail):
            dt.grant_audio(dt.COMPANION)
        self.assertNotIn(("adb", "shell", "pm", "grant", dt.COMPANION,
                          "android.permission.RECORD_AUDIO"), world.calls)

    def test_feeder_and_reader_carry_a_tone_through_a_fifo(self):
        """The real threads (no audio program): the feeder's 440 Hz tone, read back through one
        FIFO, is that tone; both stop on request."""
        d = Path(tempfile.mkdtemp(dir=SCRATCH))
        fifo = d / "f.fifo"
        os.mkfifo(fifo, 0o600)
        reader, feeder = dt.SinkReader(fifo), dt.SourceFeeder(fifo)
        reader.start()
        feeder.start()
        try:
            deadline = time.monotonic() + 10
            while reader.last_second() is None and time.monotonic() < deadline:
                time.sleep(0.05)
            raw = reader.last_second()
            self.assertIsNotNone(raw, "no second of audio within 10 s")
            self.assertEqual(len(raw), 192000)
            self.assertGreaterEqual(dt.tone_share(raw, dt.FEED_HZ), 0.99)
            import array
            a = array.array("h", raw)
            self.assertLessEqual(max(abs(x) for x in a), dt.FEED_AMP + 1)
            self.assertGreaterEqual(max(abs(x) for x in a), dt.FEED_AMP - 10)
        finally:
            feeder.stop()
            reader.stop()
        self.assertFalse(reader.thread.is_alive())
        self.assertFalse(feeder.thread.is_alive())

    def test_pactl_runs_as_a_child_and_reads_its_answer(self):
        """pactl through the real child runner, a fake under an absolute path (no PATH search):
        its argument vector, its output; a failing or missing one is a Fail."""
        d = Path(tempfile.mkdtemp(dir=SCRATCH))
        fake = d / "pactl"
        argv = d / "argv.json"
        fake.write_text(f"#!{PYTHON}\nimport json, sys\n"
                        f"json.dump(sys.argv[1:], open({str(argv)!r}, 'w'))\n"
                        "print('536870914')\n"
                        "sys.exit(3 if sys.argv[1] == 'bad' else 0)\n")
        fake.chmod(0o755)
        with patched(dt, subprocess=subprocess, PACTL=str(fake)):
            out = dt.pactl("load-module", "module-pipe-sink", "sink_name=lantern-test-sink")
            self.assertEqual(dt.module_id(out), 536870914)
            self.assertEqual(json.loads(argv.read_text()),
                             ["load-module", "module-pipe-sink", "sink_name=lantern-test-sink"])
            with self.assertRaises(dt.Fail):
                dt.pactl("bad")
        with patched(dt, subprocess=subprocess, PACTL=str(d / "missing")):
            with self.assertRaises(dt.Fail):
                dt.pactl("info")
            self.assertFalse(dt.pactl_answers())

    # -- backstops

    def test_final_cleanup_unloads_leftover_test_modules(self):
        world = FakeRigWorld()
        world.modules = {77: "sink_name=lantern-test-sink file=/run/user/1/x/sink.fifo",
                         78: "source_name=lantern-test-source file=/run/user/1/x/source.fifo",
                         79: "sink_name=lantern-test-sinker file=/tmp/y"}
        world.installed = {dt.TEST_APP_B}
        out = io.StringIO()
        with suite_process():
            sys.stdout = out
            with world.patches(systemctl=lambda *a, **k: "", systemd_env=lambda: {},
                               NESTED=None, heal_agent_leftovers=lambda: [],
                               stop_holders=lambda: None, stop_agent_windows=lambda: None):
                dt.final_cleanup(["window_sound_reaches_the_pc"], dt.SERIAL)
        unloads = sorted(c[2] for c in world.calls if c[:2] == ("pactl", "unload-module"))
        self.assertEqual(unloads, ["77", "78"])
        self.assertEqual(sorted(world.modules), [79], "a module naming another sink was touched")
        self.assertEqual(world.installed, set())
        self.assertIn(("adb", "uninstall", dt.TEST_APP_B), world.calls)
        self.assertNotIn(("adb", "uninstall", dt.TEST_APP), world.calls)
        self.assertTrue([c for c in world.calls if c[0] == "adb" and
                         "lantern-test-audio-cap" in " ".join(c)])
        self.assertIn("lantern-test-sink", out.getvalue())
        # Without an audio item in the run the backstop runs nothing.
        world = FakeRigWorld()
        with suite_process():
            sys.stdout = io.StringIO()
            with world.patches(systemctl=lambda *a, **k: "", systemd_env=lambda: {},
                               NESTED=None, heal_agent_leftovers=lambda: []):
                dt.final_cleanup([], dt.SERIAL)
        self.assertEqual(world.calls, [])

    def test_preflight_removes_audio_leftovers(self):
        world = FakeRigWorld()
        world.modules = {77: "sink_name=lantern-test-sink file=/x/sink.fifo"}
        world.installed = {dt.TEST_APP}
        out = io.StringIO()
        with world.patches(systemctl=lambda *a, **k: "",
                           systemd_env=lambda: {"LANTERN_SERIAL": dt.SERIAL}), \
                contextlib.redirect_stdout(out):
            dt.preflight(audio=True)
        self.assertEqual(world.modules, {})
        self.assertEqual(world.installed, set())
        self.assertIn("WARNING", out.getvalue())
        self.assertIn(dt.TEST_APP, out.getvalue())
        world = FakeRigWorld()
        with world.patches(systemctl=lambda *a, **k: "",
                           systemd_env=lambda: {"LANTERN_SERIAL": dt.SERIAL}), \
                contextlib.redirect_stdout(io.StringIO()):
            dt.preflight()
        self.assertEqual(world.calls, [], "a run without audio items checks nothing of audio")
        src, _ = _method_source("main")
        self.assertIn("preflight(audio=", src)

    def test_agent_records_of_the_test_app_are_valid(self):
        rec = {"key": "k", "item": "58", "serial": "s", "pkg": dt.TEST_APP, "lanternd": 1,
               "ids": [3]}
        self.assertTrue(dt.valid_window_record(rec))
        self.assertFalse(dt.valid_window_record(dict(rec, pkg="com.example.other")))

    # -- readers

    def test_audio_mixes_reads_counts_and_unknown(self):
        dumpsys = ("Audio policies:\n  Actual mode = MODE_NORMAL\n2 AudioMix, reg:true\n"
                   "1 AudioMix, reg:true\n  3 AudioMix, reg:true\n")
        self.assertEqual(dt.parse_mixes(dumpsys), 3, "only lines that start with the count")
        self.assertEqual(dt.parse_mixes("Actual mode = MODE_NORMAL\n"), 0)
        self.assertIsNone(dt.parse_mixes(""))
        self.assertIsNone(dt.parse_mixes("Can't find service: audio\n"))

        def failing(*a, **k):
            raise dt.Fail("adb: device offline")
        with patched(dt, adb=failing):
            self.assertIsNone(dt.audio_mixes())
            self.assertIsNone(dt.audio_mode())
        with patched(dt, adb=lambda *a, **k: dumpsys):
            self.assertEqual(dt.audio_mixes(), 3)
            self.assertEqual(dt.audio_mode(), "MODE_NORMAL")

    def test_audio_keys_read_the_table(self):
        seen = []

        def adb(*args, **kw):
            seen.append(args)
            if args[1] == "dumpsys":
                return "Actual mode = MODE_NORMAL\n"
            return {"mode_ringer": "2\n", "volume_music_speaker": "9\n",
                    "volume_voice_earpiece": "4\n"}[args[-1]]
        with patched(dt, adb=adb):
            keys = dt.audio_keys()
        self.assertEqual(keys, {"global mode_ringer": "2", "system volume_music_speaker": "9",
                                "system volume_voice_earpiece": "4",
                                "Actual mode": "MODE_NORMAL"})
        self.assertIn(("shell", "settings", "get", "global", "mode_ringer"), seen)
        self.assertFalse([a for a in seen if "put" in a])
        with patched(dt, adb=lambda *a, **k: "" if a[1] == "dumpsys" else "1\n"), \
                self.assertRaises(dt.Fail):
            dt.audio_keys()

    def test_children_and_helper_pids_are_tri_state(self):
        def runner(rc, out, err=""):
            def run(argv, **kw):
                runner.argv = argv
                return types.SimpleNamespace(returncode=rc, stdout=out, stderr=err)
            return types.SimpleNamespace(run=run, TimeoutExpired=subprocess.TimeoutExpired)
        line = '311 /usr/bin/pw-cat --record --raw -P { node.name="lantern-mic-3" } -'
        with patched(dt, lanternd_pid=lambda: "1000", subprocess=runner(0, line + "\n")):
            self.assertEqual(dt.pw_cat_children(), [line])
            self.assertEqual(runner.argv, ["pgrep", "-P", "1000", "-a", "pw-cat"])
        with patched(dt, lanternd_pid=lambda: "1000", subprocess=runner(1, "")):
            self.assertEqual(dt.pw_cat_children(), [])
        for rc, out in ((2, ""), (1, "garbage\n")):
            with patched(dt, lanternd_pid=lambda: "1000", subprocess=runner(rc, out)), \
                    self.assertRaises(dt.Fail):
                dt.pw_cat_children()
        with patched(dt, lanternd_pid=lambda: "0", subprocess=runner(1, "")), \
                self.assertRaises(dt.Fail):
            dt.pw_cat_children()
        self.assertEqual(dt.children_of([line], "record", 3), [line])
        self.assertEqual(dt.children_of([line], "record", 31), [])
        self.assertEqual(dt.children_of([line], "playback"), [])
        # The helper's pid: one quoted shell command; none / unreadable are different.
        with patched(dt, subprocess=runner(0, "4242\n")):
            self.assertEqual(dt.helper_main_pids(), [4242])
            self.assertEqual(runner.argv, ["adb", "-s", dt.SERIAL, "shell",
                                           "pgrep -f '^app_process / dev[.]lantern[.]helper[.]Main'"])
        with patched(dt, subprocess=runner(1, "")):
            self.assertEqual(dt.helper_main_pids(), [])
        with patched(dt, subprocess=runner(255, "", "error: no devices")), \
                self.assertRaises(dt.Fail):
            dt.helper_main_pids()

    def test_mic_link_check(self):
        good = ("lantern-test-source:capture_FL\n  |-> lantern-mic-3:input_FL\n"
                "lantern-test-source:capture_FR\n  |-> lantern-mic-3:input_FR\n"
                "lantern-mic-3:input_FL\n  |<- lantern-test-source:capture_FL\n"
                "lantern-mic-3:input_FR\n  |<- lantern-test-source:capture_FR\n"
                "Firefox:output_FL\n  |-> alsa_output.x:playback_FL\n")
        self.assertEqual(dt.mic_link_problems(good, 3), [])
        self.assertTrue(dt.mic_link_problems("", 3), "no link at all is a problem")
        other = good.replace("|<- lantern-test-source:capture_FR", "|<- alsa_input.y:capture_FR")
        self.assertTrue(dt.mic_link_problems(other, 3))

    def test_item_56_link_check_fails_on_a_monitor(self):
        monitor = ("lantern-mic-3:input_FL\n  |<- lantern-test-source:capture_FL\n"
                   "lantern-mic-3:input_FR\n  |<- alsa_output.x.monitor:monitor_FR\n")
        problems = dt.mic_link_problems(monitor, 3)
        self.assertTrue(problems)
        self.assertTrue(any("monitor" in p for p in problems))
        self.assertFalse(any("alsa_output" in p for p in problems), "a port name was printed")
        # The whole item fails on it.
        world = FakeAudioWorld()
        world.monitor_link = True
        error = world.run(56)
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("monitor", str(error))
        self.assertIn(("rig exit", 56), world.calls)

    # -- the items against the fake world

    def test_every_audio_item_passes_against_the_fake_world(self):
        for n in ITEMS_AUDIO:
            with self.subTest(n):
                world = FakeAudioWorld()
                error = world.run(n)
                self.assertIsNone(error, f"item {n}: {error!r}")
                self.assertEqual(world.windows, {}, f"item {n} left a window")
                self.assertEqual(world.calls[0][:2], ("rig enter", n))
                self.assertEqual(world.calls[-1], ("rig exit", n))
                self.assertEqual(world.settings.read_text(), "screen_off = true\n")
                self.assertIsNone(world.tone, f"item {n} left the tone running")
                for c in world.calls:  # only the test apps are started, stopped or opened
                    if c[:3] in (("adb", "shell", "am"),) or c[0] == "lantern open":
                        self.assertTrue(any(p in " ".join(c) for p in dt.TEST_APPS), c)
                    self.assertNotIn(dt.COMPANION, " ".join(map(str, c)))
        world = FakeAudioWorld()
        world.run(60)
        self.assertIn(("rig enter", 60, 1, (dt.TEST_APP, dt.TEST_APP_B)), world.calls)
        world = FakeAudioWorld()
        world.run(55)
        starts = [c for c in world.calls if c[:3] == ("adb", "shell", "am")
                  and c[3] == "start-foreground-service"]
        self.assertEqual(len(starts), 2)  # G1: the silent route run, then the tone
        # Found on the Moto: the helper never sends an all-zero block (AudioBlock.silent), so an
        # amp 0 run starts no PC player and the route can never be shown. The route run plays
        # at amplitude ROUTE_AMP: not zero, and at most 2 of 32767 (about -84 dBFS, inaudible).
        self.assertIn(f"--ei amp {dt.ROUTE_AMP} ", " ".join(starts[0]) + " ")
        self.assertTrue(1 <= dt.ROUTE_AMP <= 2, dt.ROUTE_AMP)
        argv = " ".join(starts[1])
        for want in ("-n dev.lantern.test.audio/dev.lantern.test.audio.ToneService",
                     "--ei play_hz 1000", "--ei amp 1600", "--ei secs 6", "--ei usage 2"):
            self.assertIn(want, argv)
        self.assertIn(("lantern open", dt.SERIAL, dt.TEST_APP), world.calls)

    def test_item_56_records_long_enough_for_the_capture_to_start(self):
        # Found on the Moto: the PC capture starts only after the phone reports the recording
        # (about 2-3 s), so a 5 s recording left 2 fed rec lines; the item records MIC_REC_SECS.
        world = FakeAudioWorld()
        world.run(56)
        starts = [c for c in world.calls if c[:3] == ("adb", "shell", "am")
                  and c[3] == "start-foreground-service"]
        self.assertEqual(len(starts), 1)
        argv = " ".join(starts[0]) + " "
        self.assertIn("--ei rec_src 7 ", argv)
        self.assertIn(f"--ei secs {dt.MIC_REC_SECS} ", argv)
        self.assertGreaterEqual(dt.MIC_REC_SECS, 8)

    def test_item_55_fails_on_each_broken_claim(self):
        for what, setup, want in (
                ("other tone", lambda w: setattr(w, "sink_hz", 440), "1000 Hz"),
                ("mixes unreadable", lambda w: setattr(w, "mixes_unreadable", True), "unread")):
            with self.subTest(what):
                world = FakeAudioWorld()
                setup(world)
                error = world.run(55)
                self.assertIsInstance(error, dt.Fail, what)
                self.assertIn(want, str(error))
                self.assertEqual(world.windows, {})
                self.assertIn(("rig exit", 55), world.calls)

    def test_item_59_refuses_two_helper_pids(self):
        for pids in ([4242, 4243], []):
            with self.subTest(pids):
                world = FakeAudioWorld()
                world.helper_pids = pids
                error = world.run(59)
                self.assertIsInstance(error, dt.Refused)
                self.assertIn("item 59", str(error))
                self.assertFalse([c for c in world.calls if c[:3] == ("adb", "shell", "kill")],
                                 "it killed something")
                self.assertFalse([c for c in world.calls if c[0] == "lantern open"
                                  or "start-foreground-service" in c], "it changed something")
                self.assertEqual(world.windows, {})
                self.assertIsNone(world.tone)
                self.assertIn(("rig exit", 59), world.calls)
        world = FakeAudioWorld()
        world.run(59)
        self.assertIn(("adb", "shell", "kill", "-9", "4242"), world.calls)
        # The settings table changed by the kill: the item fails.
        world = FakeAudioWorld()
        world.keys_after_kill = {"system volume_music_speaker": "15"}
        error = world.run(59)
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("volume_music_speaker", str(error))

    def test_item_57_restores_settings_on_every_path(self):
        import signal
        original = "screen_off = true\n# his comment\n"
        # Pass, and a failure at each later step: the file is his again afterwards.
        for fail_at in (None, "force-stop", "start-foreground-service"):
            with self.subTest(fail_at):
                world = FakeAudioWorld()
                world.settings.write_text(original)
                world.fail_at = fail_at
                world.run(57)
                self.assertEqual(world.settings.read_text(), original)
        world = FakeAudioWorld()
        world.capture_survives_mic_off = True  # the item fails right after its first edit
        world.settings.write_text(original)
        error = world.run(57)
        self.assertIsInstance(error, dt.Fail)
        self.assertEqual(world.settings.read_text(), original)
        # Absent before: absent after.
        world = FakeAudioWorld()
        world.settings.unlink()
        self.assertIsNone(world.run(57))
        self.assertFalse(world.settings.exists())
        # A SIGTERM in the middle (after the edit): held, the file restored, then the abort.
        world = FakeAudioWorld()
        world.settings.write_text(original)
        real_adb = world.adb

        def adb(*args, **kw):
            if args[:3] == ("shell", "am", "force-stop"):
                os.kill(os.getpid(), signal.SIGTERM)
            return real_adb(*args, **kw)
        with suite_process():
            sys.stdout = io.StringIO()
            dt.install_signal_handlers()
            with self.assertRaises(KeyboardInterrupt):
                world.run(57, adb=adb)
        self.assertEqual(world.settings.read_text(), original)
        # The writes: pc_microphone off first, then both off; never echo_cancel.
        world = FakeAudioWorld()
        writes = []
        real_write = dt.write_settings

        def spy(saved, values):
            writes.append(dict(values))
            return real_write(saved, values)
        self.assertIsNone(world.run(57, write_settings=spy))
        self.assertEqual(writes, [{"pc_microphone": "false"},
                                  {"app_sound": "false", "pc_microphone": "false"}])

    def test_negative_checks_can_fail(self):
        """Item 58's "no capture" check fails when a --record child shows after the recording
        started (not only when one is there at the first look)."""
        world = FakeAudioWorld()
        world.capture_for_agent = True
        error = world.run(58)
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("agent", str(error))
        self.assertIn(("mcp close",), world.calls)
        self.assertEqual(world.windows, {})
        # The check polls until the recording's own end, then looks once more.
        src, _ = _method_source("agent_window_gets_no_audio")
        self.assertIn("abort_if(", src)
        self.assertGreaterEqual(src.count("children_of("), 2)
        # Item 55's "no pw-cat child after the close" can fail too.
        world = FakeAudioWorld()
        orig = world.close

        def close_keeps_children(win):
            orig(win)
            world.children = lambda: ['9 /usr/bin/pw-cat --playback -P { node.name="x" } -']
        world.close = close_keeps_children
        error = world.run(55, pw_cat_children=lambda: world.children())
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("pw-cat", str(error))


class AudioRouteTests(unittest.TestCase):
    """Fix round 1, G1 (I1, M2): no item plays a sound anywhere but the test sink or feeds anything
    but the test source to the app; when that can't be shown first, the item refuses."""

    @staticmethod
    def audible_starts(world):
        return [c for c in world.calls if "start-foreground-service" in c
                and int(c[c.index("amp") + 1]) > dt.ROUTE_AMP]

    def test_items_refuse_without_the_seams_in_lanternd(self):
        for seams in (None, {}, {dt.SINK_SEAM: dt.TEST_SINK},
                      {dt.SINK_SEAM: "alsa_output.x", dt.SOURCE_SEAM: dt.TEST_SOURCE}):
            for n in ITEMS_AUDIO:
                with self.subTest(n=n, seams=seams):
                    world = FakeAudioWorld()
                    world.seams = seams
                    error = world.run(n)
                    self.assertIsInstance(error, dt.Refused)
                    self.assertIn(f"item {n}", str(error))
                    self.assertIn("nothing played or recorded", str(error))
                    self.assertFalse([c for c in world.calls if "start-foreground-service" in c
                                      or c[0] in ("lantern open", "mcp start")])
                    self.assertIn(("rig exit", n), world.calls)

    def test_seams_are_read_from_lanternds_own_environment(self):
        d = Path(tempfile.mkdtemp(dir=SCRATCH))
        (d / "4321").mkdir()
        (d / "4321" / "environ").write_bytes(
            b"PATH=/usr/bin\0LANTERN_DEBUG_AUDIO_SINK=lantern-test-sink\0"
            b"LANTERN_DEBUG_AUDIO_SOURCE=lantern-test-source\0HOME=/h\0")
        with patched(dt, PROC=d, lanternd_pid=lambda: "4321"):
            self.assertEqual(dt.lanternd_seams(), {dt.SINK_SEAM: dt.TEST_SINK,
                                                   dt.SOURCE_SEAM: dt.TEST_SOURCE})
            self.assertFalse(dt.lanternd_off_seams())
            dt.require_seams(55)
        (d / "4321" / "environ").write_bytes(b"PATH=/usr/bin\0")
        with patched(dt, PROC=d, lanternd_pid=lambda: "4321"):
            self.assertEqual(dt.lanternd_seams(), {})
            self.assertTrue(dt.lanternd_off_seams())
            with self.assertRaises(dt.Refused):
                dt.require_seams(55)
        for pid in ("0", "", "999999"):  # not running, or exited meanwhile
            with patched(dt, PROC=d, lanternd_pid=lambda pid=pid: pid):
                self.assertIsNone(dt.lanternd_seams())
                self.assertTrue(dt.lanternd_off_seams())
        (d / "77").mkdir()
        (d / "77" / "environ").mkdir()  # unreadable as a file: can't tell
        with patched(dt, PROC=d, lanternd_pid=lambda: "77"):
            with self.assertRaises(dt.Fail):
                dt.lanternd_seams()
            self.assertFalse(dt.lanternd_off_seams(), "an unreadable environment is not 'off'")
            with self.assertRaises(dt.Refused):
                dt.require_seams(55)

    def test_sound_route_is_shown_at_route_amp_before_the_tone(self):
        for n in (55, 59):
            world = FakeAudioWorld()
            self.assertIsNone(world.run(n))
            starts = [c for c in world.calls if "start-foreground-service" in c]
            first = starts[0]
            self.assertEqual(first[first.index("amp") + 1], str(dt.ROUTE_AMP), n)
            self.assertEqual(first[first.index("play_hz") + 1], "1000", n)
            # The route (children, then pw-link) is read between the silent and the real start.
            i, j = world.calls.index(starts[0]), world.calls.index(starts[1])
            self.assertIn(("pgrep",), world.calls[i:j])
            self.assertGreater(int(starts[1][starts[1].index("amp") + 1]), dt.ROUTE_AMP)

    def test_a_player_without_the_test_target_fails_before_any_audible_tone(self):
        for n in (55, 59):
            for knob, value in (("player_target", None), ("player_target", "alsa_output.x"),
                                ("sound_link", "alsa_output.pci-0000.analog-stereo:playback_FL"),
                                ("sound_link", "lantern-test-sink.monitor:monitor_FL")):
                with self.subTest(n=n, knob=knob, value=value):
                    world = FakeAudioWorld()
                    setattr(world, knob, value)
                    error = world.run(n)
                    self.assertIsInstance(error, dt.Abort)
                    self.assertTrue("non-test device" in str(error) or "monitor" in str(error),
                                    str(error))
                    self.assertEqual(self.audible_starts(world), [])
                    self.assertNotIn("alsa_output", str(error), "a port of his was printed")
                    self.assertEqual(world.windows, {})
                    self.assertIn(("rig exit", n), world.calls)

    def test_a_route_not_shown_in_time_refuses(self):
        world = FakeAudioWorld()
        world.links = lambda: ""  # the player never shows a link
        error = world.run(55)
        self.assertIsInstance(error, dt.Refused)
        self.assertIn("nothing audible was played", str(error))
        self.assertEqual(self.audible_starts(world), [])

    def test_a_capture_linked_elsewhere_ends_56_and_57_at_once(self):
        for n in (56, 57):
            for knob, value in (("mic_target", None), ("mic_target", "alsa_input.x"),
                                ("monitor_link", True)):
                with self.subTest(n=n, knob=knob):
                    world = FakeAudioWorld()
                    setattr(world, knob, value)
                    error = world.run(n)
                    self.assertIsInstance(error, dt.Abort)
                    self.assertTrue("non-test device" in str(error) or "monitor" in str(error))
                    self.assertEqual(world.windows, {})
                    self.assertIsNone(world.tone)
        # 57 judges no recording before its capture's route is shown: the settings edit comes
        # after it.
        world = FakeAudioWorld()
        world.mic_target = None
        world.run(57)
        self.assertEqual(world.settings.read_text(), "screen_off = true\n")

    def test_rig_and_backstop_unload_only_off_the_seams(self):
        """M2: the unload waits for lanternd off the seams (or not running); otherwise the
        modules stay and the line says what is left and how to remove it."""
        for seams, unloaded in (({}, True), (None, True),
                                ({dt.SINK_SEAM: dt.TEST_SINK}, False)):
            with self.subTest(seams=seams):
                world = FakeRigWorld()
                world.modules = {77: "sink_name=lantern-test-sink file=/x/sink.fifo"}
                world.seams = seams
                out = io.StringIO()
                with suite_process():
                    sys.stdout = out
                    with world.patches(systemctl=lambda *a, **k: "", systemd_env=lambda: {},
                                       NESTED=None, heal_agent_leftovers=lambda: [],
                                       stop_holders=lambda: None,
                                       stop_agent_windows=lambda: None):
                        dt.final_cleanup(["window_sound_reaches_the_pc"], dt.SERIAL)
                self.assertEqual(world.modules == {}, unloaded)
                if not unloaded:
                    self.assertIn("left lantern-test-sink/lantern-test-source loaded (module(s) "
                                  "77)", out.getvalue())
                    self.assertIn("systemctl --user unset-environment", out.getvalue())
        # The rig's own unload: lanternd's environment unreadable counts as on the seams.
        world = FakeRigWorld()
        with world.patches():
            rig = dt.AudioRig(55)
            rig.__enter__()

            def unreadable():
                raise dt.Fail("cannot read lanternd's environment (PermissionError)")
            with patched(dt, lanternd_seams=unreadable), self.assertRaises(dt.Fail) as cm:
                rig.__exit__(None, None, None)
        self.assertIn("left lantern-test-sink", str(cm.exception))
        self.assertEqual(sorted(world.modules), [41, 42])
        self.assertEqual(world.installed, set())


class AudioCleanupOrderTests(unittest.TestCase):
    """Fix round 1, G3 (M3, M4, M5, M7)."""

    def systemctl_into(self, world):
        def systemctl(*args, check_rc=True):
            world.calls.append(("systemctl",) + args)
            return ""
        return systemctl

    def test_cap_and_apps_go_before_the_restart_and_nodes_after(self):
        """M3, in the final cleanup and in the preflight."""
        for where in ("final", "preflight"):
            with self.subTest(where):
                world = FakeRigWorld()
                world.cap_file = True
                world.installed = {dt.TEST_APP}
                world.modules = {77: "sink_name=lantern-test-sink file=/x/sink.fifo"}
                env = {"LANTERN_SERIAL": "other", dt.SINK_SEAM: dt.TEST_SINK}
                out = io.StringIO()
                with suite_process():
                    sys.stdout = out
                    with world.patches(systemctl=self.systemctl_into(world),
                                       systemd_env=lambda: dict(env), NESTED=None,
                                       heal_agent_leftovers=lambda: [],
                                       stop_holders=lambda: None,
                                       stop_agent_windows=lambda: None):
                        if where == "final":
                            dt.final_cleanup(["window_audio_settings_off"], "other")
                        else:
                            dt.preflight(audio=True)
                calls = world.calls
                restart = calls.index(("systemctl", "restart", dt.UNIT))
                cap = next(i for i, c in enumerate(calls) if "lantern-test-audio-cap" in " ".join(c))
                uninstall = calls.index(("adb", "uninstall", dt.TEST_APP))
                unload = calls.index(("pactl", "unload-module", "77"))
                self.assertLess(cap, restart)
                self.assertLess(uninstall, restart)
                self.assertGreater(unload, restart)
                self.assertFalse(world.cap_file)
                self.assertIn(dt.AUDIO_CAP_FILE, out.getvalue())

    def test_seams_are_owed_before_the_environment_changes(self):
        """M4: a signal right after manager_env set the seams still has the rig put them back."""
        world = FakeRigWorld()
        world.env_enter_raises = True
        with world.patches(), self.assertRaises(KeyboardInterrupt):
            with dt.AudioRig(55):
                self.fail("the rig went on")
        self.assertIn(("env exit",), world.calls)
        self.assertEqual(world.seams, {})
        self.assertEqual(world.modules, {})
        self.assertEqual(world.installed, set())

    def test_item_57_reads_the_mixes_again_after_the_silent_run(self):
        """M5: a rule that shows only after the app played with both settings off fails 57."""
        world = FakeAudioWorld()
        world.late_mixes = 2
        error = world.run(57)
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("after the app played with both settings off", str(error))
        self.assertEqual(world.settings.read_text(), "screen_off = true\n")

    def test_item_57_records_settings_before_its_first_edit(self):
        """M7: the original bytes are in the suite's state file before the first write and
        dropped once the file is his again."""
        original = b"screen_off = true\n# his \xc3\xa9 comment\n"
        world = FakeAudioWorld()
        world.settings.write_bytes(original)
        seen = []
        real_write = dt.write_settings

        written = []

        def spy(saved, values):
            state = json.loads(world.state_path.read_text())
            seen.append(state[dt.SETTINGS_OWED])
            real_write(saved, values)
            written.append(world.settings.read_bytes())
        self.assertIsNone(world.run(57, write_settings=spy))
        import base64
        b64 = [base64.b64encode(w).decode() for w in written]
        self.assertEqual(len(written), 2)
        # N2: each exact content is recorded before it is written.
        self.assertEqual(seen[0], {"absent": False, "b64": base64.b64encode(original).decode(),
                                   "wrote": b64[:1]})
        self.assertEqual(seen[1]["wrote"], b64)
        self.assertNotIn(dt.SETTINGS_OWED, json.loads(world.state_path.read_text()))
        self.assertEqual(world.settings.read_bytes(), original)
        # A state file that can't be read: the item fails before any edit.
        world = FakeAudioWorld()
        world.state_path.write_text("{not json")
        error = world.run(57)
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("not editing settings.toml", str(error))
        self.assertEqual(world.settings.read_text(), "screen_off = true\n")
        self.assertEqual(world.state_path.read_text(), "{not json")

    def heal(self, rec, before):
        """preflight() with settings.toml holding `before` (None: absent) and the record `rec`:
        (settings.toml after, the state after, what was printed)."""
        d = Path(tempfile.mkdtemp(dir=SCRATCH))
        settings, state = d / "settings.toml", d / "state.json"
        if before is not None:
            settings.write_bytes(before)
        state.write_text(json.dumps({"post_notifications": {}, dt.SETTINGS_OWED: rec}
                                    if rec is not None else {}))
        quiet = dict(systemctl=lambda *a, **k: "",
                     systemd_env=lambda: {"LANTERN_SERIAL": dt.SERIAL},
                     settings_file=lambda: settings, suite_state_file=lambda: state,
                     note=lambda m: None)
        out = io.StringIO()
        with patched(dt, **quiet), contextlib.redirect_stdout(out):
            dt.preflight()
        return (settings.read_bytes() if settings.exists() else None,
                json.loads(state.read_text()), out.getvalue())

    @staticmethod
    def rec(original, *wrote):
        import base64
        enc = lambda b: base64.b64encode(b).decode()  # noqa: E731
        base = {"absent": True} if original is None else {"absent": False, "b64": enc(original)}
        return dict(base, wrote=[enc(w) for w in wrote])

    ORIGINAL = b"screen_off = true\n"
    MIC_OFF = dt.settings_bytes(ORIGINAL, {"pc_microphone": "false"})
    BOTH_OFF = dt.settings_bytes(ORIGINAL, {"app_sound": "false", "pc_microphone": "false"})

    def test_preflight_puts_back_a_file_unchanged_since_item_57(self):
        """M7, N2: a run killed during item 57 (SIGKILL: no cleanup ran) is healed by the next
        preflight while settings.toml still holds exactly what item 57 wrote."""
        for now in (self.MIC_OFF, self.BOTH_OFF):
            with self.subTest(now=now):
                after, state, out = self.heal(self.rec(self.ORIGINAL, self.MIC_OFF,
                                                       self.BOTH_OFF), now)
                self.assertEqual(after, self.ORIGINAL)
                self.assertNotIn(dt.SETTINGS_OWED, state)
                self.assertIn("post_notifications", state)
                self.assertIn("put back settings.toml as item 57 found it", out)
        after, state, out = self.heal(self.rec(None, b"pc_microphone = false\n"),
                                      b"pc_microphone = false\n")
        self.assertIsNone(after, "an absent original is absent again")
        self.assertNotIn(dt.SETTINGS_OWED, state)

    def test_preflight_never_overwrites_a_file_he_changed_since(self):
        """N2: he ticked the PC microphone row (or edited another key) after the killed run:
        not written, the record dropped, one WARNING naming the keys to check."""
        for now in (dt.settings_bytes(self.MIC_OFF, {"pc_microphone": "true"}),
                    self.BOTH_OFF + b"clipboard_sync = false\n", None):
            with self.subTest(now=now):
                after, state, out = self.heal(self.rec(self.ORIGINAL, self.MIC_OFF,
                                                       self.BOTH_OFF), now)
                self.assertEqual(after, now, "his file was written")
                self.assertNotIn(dt.SETTINGS_OWED, state)
                self.assertEqual(out.count("WARNING"), 1)
                self.assertIn("changed after item 57", out)
                self.assertIn("app_sound and pc_microphone", out)

    def test_preflight_drops_an_unneeded_or_invalid_record_untouched(self):
        # The file already as found: nothing written, nothing printed.
        after, state, out = self.heal(self.rec(self.ORIGINAL, self.MIC_OFF), self.ORIGINAL)
        self.assertEqual(after, self.ORIGINAL)
        self.assertNotIn(dt.SETTINGS_OWED, state)
        self.assertEqual(out, "")
        import base64
        for rec in ({"absent": False, "b64": base64.b64encode(self.ORIGINAL).decode()},  # no wrote
                    {"absent": False, "b64": 7, "wrote": []},
                    {"absent": True, "wrote": ["!!"]}):
            with self.subTest(rec=rec):
                after, state, out = self.heal(rec, self.MIC_OFF)
                self.assertEqual(after, self.MIC_OFF)
                self.assertNotIn(dt.SETTINGS_OWED, state)
                self.assertIn("invalid", out)
        # No record: settings.toml untouched, nothing printed.
        after, state, out = self.heal(None, b"app_sound = false\n")
        self.assertEqual(after, b"app_sound = false\n")
        self.assertEqual(out, "")

    def test_item_57_waits_for_its_captures_links_before_editing(self):
        """N1: a capture started with the test target but not linked yet is not routed: 57
        fails without editing settings.toml (56 fails too)."""
        for n in (56, 57):
            with self.subTest(n):
                world = FakeAudioWorld()
                world.mic_links = False
                writes = []
                error = world.run(n, write_settings=lambda *a: writes.append(a),
                                  owe_settings=lambda *a: writes.append(a))
                self.assertIsInstance(error, dt.Fail)
                self.assertEqual(writes, [])
                self.assertEqual(world.settings.read_text(), "screen_off = true\n")
                self.assertEqual(world.windows, {})
        world = FakeAudioWorld()
        world.mic_links = False
        with world.patches():
            world.open(dt.TEST_APP)
            world.adb("shell", "am", "start-foreground-service", "-n",
                      f"{dt.TEST_APP}/{dt.TONE_SERVICE}", "--ei", "rec_src", "7", "--ei",
                      "secs", "5", "--es", "tag", "t")
            self.assertTrue(dt.children_of(dt.pw_cat_children(), "record", 1))
            self.assertFalse(dt.mic_routed(1))
            world.mic_links = True
            self.assertTrue(dt.mic_routed(1))

    def test_item_57_gives_the_capture_end_two_polls_and_child_wait(self):
        """m2: after the settings.toml edit the capture's end gets two settings-file polls plus
        CHILD_WAIT (about 7 s), not CHILD_WAIT alone (the poll alone can take 2 s)."""
        self.assertEqual(dt.SETTINGS_POLL, 2.0)
        self.assertEqual(dt.MIC_OFF_WAIT, 2 * dt.SETTINGS_POLL + dt.CHILD_WAIT)
        self.assertEqual(dt.MIC_OFF_WAIT, 7.0)
        world = FakeAudioWorld()
        waits = {}

        def wait(what, timeout, fn, interval=0.1):
            waits.setdefault(what, timeout)
            return _fast_wait(what, timeout, fn, interval)
        self.assertIsNone(world.run(57, wait_until=wait))
        self.assertEqual(waits["the capture ends after pc_microphone = false"], dt.MIC_OFF_WAIT)
        self.assertEqual(waits["status says the PC microphone was turned off"], dt.MIC_OFF_WAIT)

    def test_not_running_needs_no_lantern_daemon_in_proc(self):
        """N3: MainPID 0 (or gone) is "not running" only when /proc lists no `lantern daemon`
        of this user; otherwise lanternd can't be shown off the seams and the modules stay."""
        d = Path(tempfile.mkdtemp(dir=SCRATCH))
        with patched(dt, PROC=d, lanternd_pid=lambda: "0"):
            self.assertIsNone(dt.lanternd_seams())
            self.assertTrue(dt.lanternd_off_seams())
        daemon = d / "5150"
        daemon.mkdir()
        (daemon / "status").write_text(f"Name:\tlantern\nUid:\t{os.getuid()}\t{os.getuid()}\n")
        (daemon / "cmdline").write_bytes(b"/home/x/.local/bin/lantern\0daemon\0")
        for pid in ("0", "", "999999"):
            with self.subTest(pid=pid), patched(dt, PROC=d, lanternd_pid=lambda pid=pid: pid):
                with self.assertRaises(dt.Fail):
                    dt.lanternd_seams()
                self.assertFalse(dt.lanternd_off_seams())
                with self.assertRaises(dt.Refused):
                    dt.require_seams(55)
        # The backstop then leaves the modules loaded, with the existing line.
        world = FakeRigWorld()
        world.modules = {77: "sink_name=lantern-test-sink file=/x/sink.fifo"}
        out = io.StringIO()
        with suite_process():
            sys.stdout = out
            with world.patches(systemctl=lambda *a, **k: "", systemd_env=lambda: {},
                               NESTED=None, heal_agent_leftovers=lambda: [],
                               stop_holders=lambda: None, stop_agent_windows=lambda: None,
                               lanternd_seams=_REAL_LANTERND_SEAMS, PROC=d,
                               lanternd_pid=lambda: "0"):
                dt.final_cleanup(["window_sound_reaches_the_pc"], dt.SERIAL)
        self.assertEqual(sorted(world.modules), [77])
        self.assertIn("left lantern-test-sink/lantern-test-source loaded", out.getvalue())


class AudioGuardTests(unittest.TestCase):
    """Fix round 1, G2 (I2, M1): every refusal, guard, cleanup step and item judgement of items
    55-60 has a self-test that fails when it is removed."""

    # -- I2

    def test_item_59_kills_nothing_when_the_helper_pid_changed(self):
        world = FakeAudioWorld()
        reads = iter([[4242], [4343]])
        error = world.run(59, helper_main_pids=lambda serial=None: next(reads))
        self.assertIsInstance(error, dt.Fail)
        self.assertIn("pid changed", str(error))
        self.assertFalse([c for c in world.calls if c[:3] == ("adb", "shell", "kill")])
        self.assertEqual(world.windows, {})

    def test_guard_refuses_another_child_or_window_before_opening(self):
        for what in ("child", "window"):
            for n in ITEMS_AUDIO:
                with self.subTest(what=what, n=n):
                    world = FakeAudioWorld()
                    if what == "child":
                        world.extra_children.append(
                            '9 /usr/bin/pw-cat --playback -P { node.name="lantern-sound-9" } -')
                    else:
                        world.open(dt.TEST_APP)
                        world.calls.clear()
                    error = world.run(n)
                    self.assertIsInstance(error, dt.Fail)
                    self.assertNotIsInstance(error, dt.CannotJudge)
                    self.assertIn(f"item {n}", str(error))
                    self.assertIn("pw-cat child" if what == "child" else "already has a Lantern "
                                  "window", str(error))
                    self.assertFalse([c for c in world.calls if c[0] in (
                        "lantern open", "mcp start") or "start-foreground-service" in c])

    def test_item_59_closes_its_window_when_it_fails_after_the_open(self):
        world = FakeAudioWorld()
        world.fail_at = "start-foreground-service"
        error = world.run(59)
        self.assertIsInstance(error, dt.Fail)
        self.assertIn(("lantern open", dt.SERIAL, dt.TEST_APP), world.calls)
        self.assertEqual(world.windows, {})

    def test_an_install_or_cap_that_took_effect_before_failing_is_undone(self):
        for step, left in (("install -r", "app"), ("echo 1 >", "cap")):
            with self.subTest(step):
                world = FakeRigWorld()
                world.fail_after = step
                with world.patches(), self.assertRaises(dt.Fail):
                    with dt.AudioRig(60, cap=1):
                        self.fail("the rig went on")
                self.assertEqual(world.installed, set())
                self.assertIn(("adb", "uninstall", dt.TEST_APP), world.calls)
                if left == "cap":
                    self.assertFalse(world.cap_file)
                    self.assertIn(("adb", "shell", "rm", "-f", dt.AUDIO_CAP_FILE), world.calls)

    # -- M1: each judgement, one knob

    JUDGEMENTS = [
        (55, "keys during the tone", lambda w: w.keys_during.update(
            {"system volume_music_speaker": "15"}), "audio settings changed"),
        (55, "dev not 25", lambda w: setattr(w, "play_dev_rule", 2), "routed to"),
        (55, "a second player", lambda w: setattr(w, "extra_playback", True),
         "want exactly one"),
        (56, "a capture before recording", lambda w: setattr(w, "stray_record", True),
         "before the app records"),
        (56, "echo on", lambda w: setattr(w, "echo", "on"), "echo off"),
        (56, "the feed not heard", lambda w: setattr(w, "rec_share", "0.500"),
         "want at least 3"),
        (57, "amp 0 on the submix", lambda w: setattr(w, "dev_off", 25), "want none"),
        (57, "a rule with both off", lambda w: setattr(w, "off_rule_until_tone", True),
         "with both settings off, want"),
        (58, "an agent's window gets rules", lambda w: setattr(w, "agent_extra", True),
         "for an agent's window"),
        (59, "rules survive the kill", lambda w: setattr(w, "rules_survive_kill", True),
         "the rules gone with the helper"),
        (59, "a child survives the kill", lambda w: setattr(w, "children_survive_kill", True),
         "no pw-cat child after the helper's kill"),
        (60, "the cap ignored", lambda w: setattr(w, "cap_ignored", True), "unavailable"),
        (60, "the limited window gets rules", lambda w: setattr(w, "limited_rule", True),
         "the first window's two rules only"),
    ]

    def test_each_item_judgement_can_fail(self):
        for n, what, knob, want in self.JUDGEMENTS:
            with self.subTest(n=n, what=what):
                world = FakeAudioWorld()
                knob(world)
                error = world.run(n)
                self.assertIsInstance(error, dt.Fail, what)
                self.assertNotIsInstance(error, dt.CannotJudge, what)
                self.assertIn(want, str(error))
                self.assertEqual(world.windows, {})
                self.assertIn(("rig exit", n), world.calls)
                self.assertEqual(world.settings.read_text(), "screen_off = true\n")


if __name__ == "__main__":
    unittest.main()
