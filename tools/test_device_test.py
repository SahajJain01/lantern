#!/usr/bin/env python3
"""Self-tests of tools/device_test.py's pure parts. No phone, adb, lanternd or desktop tool runs:
the module is imported with TMPDIR in a scratch dir (its LOG_DIR lands there) and its `sh` and
its subprocess run/Popen are replaced by ones that fail the test; XDG config/state/data dirs
point into the scratch dir while the tests run.

    TMPDIR=$(mktemp -d) python3 -m unittest tools/test_device_test.py -v
"""
import contextlib
import importlib.util
import io
import os
from pathlib import Path
import json
import shutil
import subprocess
import sys
import tempfile
import types
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
SCRATCH = tempfile.mkdtemp(prefix="lantern-device-selftest-")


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


dt = _load()
XDG = {var: os.path.join(SCRATCH, var.lower()) for var in
       ("XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME")}
_saved_xdg = {}


def setUpModule():
    # Any path the module derives (settings.toml, device records, menu entries) lands in SCRATCH.
    for var, d in XDG.items():
        _saved_xdg[var] = os.environ.get(var)
        os.makedirs(d, exist_ok=True)
        os.environ[var] = d


def tearDownModule():
    for var, v in _saved_xdg.items():
        if v is None:
            os.environ.pop(var, None)
        else:
            os.environ[var] = v
    shutil.rmtree(SCRATCH, ignore_errors=True)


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


def released_state(**over):
    st = {"panel": "Off", "wakefulness": "Asleep", "displays": ["0"], "forwards": [],
          "helper_pids": []}
    st.update(over)
    return st


class DeviceTestSelfTests(unittest.TestCase):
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
        log = """\u2023 Type=method_call  Endian=l  Flags=0  Version=1 Cookie=12  Timestamp="x"
  Sender=:1.55  Destination=org.freedesktop.Notifications  Path=/org/freedesktop/Notifications  Interface=org.freedesktop.Notifications  Member=Notify
  UniqueName=:1.55
  MESSAGE "susssasa{sv}i" {
          STRING "Lantern";
          UINT32 0;
          STRING "smartphone";
          STRING "Connect your Xiaomi 11T Pro";
          STRING "Settings is on your Xiaomi 11T Pro. Connect it to open Settings here.";
          ARRAY "s" {
                  STRING "connect";
                  STRING "Connect";
          };
          ARRAY "{sv}" {
          };
          INT32 -1;
  };

\u2023 Type=method_call  Endian=l  Flags=0  Version=1 Cookie=7  Timestamp="x"
  Sender=:1.80  Destination=org.freedesktop.Notifications  Path=/org/freedesktop/Notifications  Interface=org.freedesktop.Notifications  Member=Notify
  MESSAGE "susssasa{sv}i" {
          STRING "other";
          UINT32 0;
          STRING "";
          STRING "Someone else";
          STRING "";
          ARRAY "s" {
          };
  };

\u2023 Type=method_return  Endian=l  Flags=1  Version=1 Cookie=40  ReplyCookie=7  Timestamp="x"
  Sender=:1.20  Destination=:1.80
  MESSAGE "u" {
          UINT32 99;
  };

\u2023 Type=method_return  Endian=l  Flags=1  Version=1 Cookie=41  ReplyCookie=12  Timestamp="x"
  Sender=:1.20  Destination=:1.55
  MESSAGE "u" {
          UINT32 17;
  };

\u2023 Type=method_call  Endian=l  Flags=0  Version=1 Cookie=13  Timestamp="x"
  Sender=:1.55  Destination=org.freedesktop.Notifications  Path=/org/freedesktop/Notifications  Interface=org.freedesktop.Notifications  Member=CloseNotification
  MESSAGE "u" {
          UINT32 17;
  };
"""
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
        cut = log[:log.index("Cookie=41")]
        self.assertIsNone(dt.monitor_calls(cut)[0]["id"])

    def test_monitor_calls_reads_header_keys_from_header_lines_only(self):
        """R10 (3): a body string that looks like header keys never redirects a call."""
        log = """\u2023 Type=method_call  Endian=l  Flags=0  Version=1 Cookie=12  Timestamp="x"
  Sender=:1.55  Destination=org.freedesktop.Notifications  Path=/org/freedesktop/Notifications  Interface=org.freedesktop.Notifications  Member=Notify
  UniqueName=:1.55
  MESSAGE "susssasa{sv}i" {
          STRING "Lantern";
          UINT32 0;
          STRING "smartphone";
          STRING "A Cookie=99 Sender=:1.9 is plugged in";
          STRING "Type=method_return Member=CloseNotification ReplyCookie=3";
          ARRAY "s" {
          };
          ARRAY "{sv}" {
          };
          INT32 -1;
  };

\u2023 Type=method_return  Endian=l  Flags=1  Version=1 Cookie=41  ReplyCookie=12  Timestamp="x"
  Sender=:1.20  Destination=:1.55
  MESSAGE "u" {
          UINT32 17;
  };
"""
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


if __name__ == "__main__":
    unittest.main()


# --- Plan 6 Task 6: phone notification items and the monitors' privacy filter ---------------

_NOTIFY_LANTERN = """\u2023 Type=method_call  Endian=l  Flags=0  Version=1 Cookie=12  Timestamp="x"
  Sender=:1.55  Destination=org.freedesktop.Notifications  Path=/org/freedesktop/Notifications  Interface=org.freedesktop.Notifications  Member=Notify
  UniqueName=:1.55
  MESSAGE "susssasa{sv}i" {
          STRING "Lantern";
          UINT32 0;
          STRING "smartphone";
          STRING "Connect your Xiaomi 11T Pro";
          STRING "Settings is on your Xiaomi 11T Pro.";
          ARRAY "s" {
          };
          ARRAY "{sv}" {
          };
          INT32 -1;
  };

"""

_NOTIFY_PHONE = """\u2023 Type=method_call  Endian=l  Flags=0  Version=1 Cookie=14  Timestamp="x"
  Sender=:1.55  Destination=org.freedesktop.Notifications  Path=/org/freedesktop/Notifications  Interface=org.freedesktop.Notifications  Member=Notify
  UniqueName=:1.55
  MESSAGE "susssasa{sv}i" {
          STRING "Lantern test";
          UINT32 21;
          STRING "";
          STRING "Lantern test lantern-test-1-1";
          STRING "Synthetic text lantern-test-1-1 &lt;b&gt;&amp;";
          ARRAY "s" {
                  STRING "default";
                  STRING "Open";
          };
          ARRAY "{sv}" {
                  DICT_ENTRY "sv" {
                          STRING "urgency";
                          VARIANT "y" {
                                  BYTE 1;
                          };
                  };
                  DICT_ENTRY "sv" {
                          STRING "desktop-entry";
                          VARIANT "s" {
                                  STRING "lantern.dev.lantern.companion";
                          };
                  };
                  DICT_ENTRY "sv" {
                          STRING "x-kde-origin-name";
                          VARIANT "s" {
                                  STRING "Xiaomi 11T Pro";
                          };
                  };
          };
          INT32 -1;
  };

"""

_NOTIFY_FOREIGN = """\u2023 Type=method_call  Endian=l  Flags=0  Version=1 Cookie=7  Timestamp="x"
  Sender=:1.80  Destination=org.freedesktop.Notifications  Path=/org/freedesktop/Notifications  Interface=org.freedesktop.Notifications  Member=Notify
  MESSAGE "susssasa{sv}i" {
          STRING "Chat";
          UINT32 0;
          STRING "";
          STRING "PRIVATE sender";
          STRING "PRIVATE body";
          ARRAY "s" {
          };
          ARRAY "{sv}" {
          };
          INT32 -1;
  };

"""

_REPLY_FOREIGN_TEXT = """\u2023 Type=method_return  Endian=l  Flags=1  Version=1 Cookie=50  ReplyCookie=9  Timestamp="x"
  Sender=:1.20  Destination=:1.80
  MESSAGE "ssss" {
          STRING "PRIVATE server";
          STRING "KDE";
          STRING "1";
          STRING "1.2";
  };

"""

_REPLY_ID = """\u2023 Type=method_return  Endian=l  Flags=1  Version=1 Cookie=41  ReplyCookie=14  Timestamp="x"
  Sender=:1.20  Destination=:1.55
  MESSAGE "u" {
          UINT32 21;
  };

"""

_CLOSE = """\u2023 Type=method_call  Endian=l  Flags=0  Version=1 Cookie=15  Timestamp="x"
  Sender=:1.55  Destination=org.freedesktop.Notifications  Path=/org/freedesktop/Notifications  Interface=org.freedesktop.Notifications  Member=CloseNotification
  MESSAGE "u" {
          UINT32 21;
  };

"""

_CLOSED_SIGNAL = """\u2023 Type=signal  Endian=l  Flags=1  Version=1 Cookie=60  Timestamp="x"
  Sender=:1.20  Path=/org/freedesktop/Notifications  Interface=org.freedesktop.Notifications  Member=NotificationClosed
  MESSAGE "uu" {
          UINT32 21;
          UINT32 2;
  };

"""

_ACTION_SIGNAL = """\u2023 Type=signal  Endian=l  Flags=1  Version=1 Cookie=61  Timestamp="x"
  Sender=:1.20  Path=/org/freedesktop/Notifications  Interface=org.freedesktop.Notifications  Member=ActionInvoked
  MESSAGE "us" {
          UINT32 21;
          STRING "default";
  };

"""

_MONITOR = (_NOTIFY_LANTERN + _NOTIFY_FOREIGN + _REPLY_FOREIGN_TEXT + _NOTIFY_PHONE + _REPLY_ID
            + _CLOSE + _CLOSED_SIGNAL + _ACTION_SIGNAL)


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
                                          lambda b: dt.keep_marked(b, "lantern-test-1-"))
        text = "".join(kept)
        self.assertNotIn("PRIVATE", text)
        self.assertIn("Lantern test lantern-test-1-1", text)
        self.assertNotIn("Connect your", text, "Lantern's own notices carry no marker")
        # The id reply, the close, the signals: kept; the foreign Notify, its text reply and
        # Lantern's own notice: dropped.
        self.assertEqual(len(kept), 5, kept)
        self.assertEqual(dropped, 3)
        calls = dt.monitor_calls(text)
        self.assertEqual([(c["member"], c["id"]) for c in calls],
                         [("Notify", 21), ("CloseNotification", 21)])
        self.assertEqual(dt.monitor_signals(text),
                         [{"member": "NotificationClosed", "id": 21, "reason": 2},
                          {"member": "ActionInvoked", "id": 21, "action": "default"}])

    def test_notify_monitor_drops_foreign_notifies(self):
        kept, dropped = dt.filter_monitor(_lines(_MONITOR), dt.keep_lantern)
        text = "".join(kept)
        self.assertNotIn("PRIVATE", text)
        self.assertNotIn("Synthetic", text, "a phone notification's app_name isn't Lantern")
        self.assertIn("Connect your Xiaomi 11T Pro", text)
        self.assertEqual(dropped, 3)
        self.assertEqual([c["summary"] for c in dt.monitor_calls(text) if c["member"] == "Notify"],
                         ["Connect your Xiaomi 11T Pro"])

    def test_textless_blocks(self):
        for block in (_REPLY_ID, _CLOSE, _CLOSED_SIGNAL, _ACTION_SIGNAL):
            self.assertTrue(dt.textless(block), block)
        for block in (_NOTIFY_LANTERN, _NOTIFY_FOREIGN, _REPLY_FOREIGN_TEXT, _NOTIFY_PHONE):
            self.assertFalse(dt.textless(block), block)
        # A one-UINT32 body only: a reply carrying a string too is not text-free.
        self.assertFalse(dt.textless(_REPLY_ID.replace("UINT32 21;", "UINT32 21;\n          STRING \"x\";")))

    def test_monitor_streams_are_split_on_block_ends(self):
        """A block counts once its closing `};` is read, so a waiter sees the last message
        without the next one arriving."""
        kept = []
        watch = dt.BusWatch.__new__(dt.BusWatch)
        watch.keep, watch.blocks, watch.dropped, watch.f = dt.keep_lantern, kept, 0, None
        import threading
        watch.lock = threading.Lock()
        for block in dt.monitor_blocks(_lines(_NOTIFY_LANTERN)):
            watch.take(block)
        self.assertEqual(len(kept), 1)
        self.assertIn("Connect your", kept[0])

    def test_monitor_calls_reads_hints(self):
        (call,) = [c for c in dt.monitor_calls(_NOTIFY_PHONE + _REPLY_ID) if c["member"] == "Notify"]
        self.assertEqual(call["app"], "Lantern test")
        self.assertEqual(call["icon"], "")
        self.assertEqual(call["replaces"], 21)
        self.assertEqual(call["id"], 21)
        self.assertEqual(call["actions"], ["default", "Open"])
        self.assertEqual(call["hints"], {"desktop-entry": "lantern.dev.lantern.companion",
                                         "x-kde-origin-name": "Xiaomi 11T Pro"})
        (lantern,) = dt.monitor_calls(_NOTIFY_LANTERN)
        self.assertEqual((lantern["app"], lantern["hints"]), ("Lantern", {}))

    def test_bus_strings_are_unescaped(self):
        self.assertEqual(dt.unbus(r"a \"b\" \\ c"), 'a "b" \\ c')
        self.assertEqual(dt.unbus("Synthetic ✓ &lt;b&gt;"), "Synthetic ✓ &lt;b&gt;")
        self.assertEqual(dt.unbus(r"\342\234\223"), "✓")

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
        """R8: no item revokes POST_NOTIFICATIONS (a revoke kills the companion's process)."""
        text = (HERE / "device_test.py").read_text()
        self.assertNotIn("pm revoke", text)
        self.assertNotIn('"revoke"', text)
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
        self.assertTrue(dt.keep_marked(_NOTIFY_PHONE.replace("Lantern test lantern-test-1-1",
                                                             "Lantern test 42 lantern-test-1-1"),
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

    def test_sigterm_and_sighup_unwind_like_an_exception(self):
        import signal
        saved = {s: signal.getsignal(s) for s in (signal.SIGTERM, signal.SIGHUP)}
        try:
            dt.install_signal_handlers()
            for sig in (signal.SIGTERM, signal.SIGHUP):
                unwound = []
                with self.assertRaises(KeyboardInterrupt):
                    try:
                        os.kill(os.getpid(), sig)
                        import time as _t
                        _t.sleep(5)
                    finally:
                        unwound.append(sig)
                self.assertEqual(unwound, [sig])
        finally:
            for s, h in saved.items():
                signal.signal(s, h)
