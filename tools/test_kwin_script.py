#!/usr/bin/env python3
"""Self-tests of Lantern's KWin script (`host/lantern/assets/kwin-agent-focus.js`, item 48) under
node with a fake KWin `workspace`, `callDBus` and `QTimer`: only a window whose pid lanternd
lists as an agent's gives focus back; every other window keeps what KWin gave it.

Also `tools/build.py uninstall`'s unload of that script (with a fake `qdbus6`).

Run: python3 -m unittest tools/test_kwin_script.py -v   (the script's tests are skipped when
node is not on PATH)
"""

import contextlib
import io
import json
import os
import shutil
import subprocess
import tempfile
import unittest
import unittest.mock

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCRIPT = os.path.join(ROOT, "host", "lantern", "assets", "kwin-agent-focus.js")
NODE = shutil.which("node")

# A fake KWin: windows are {internalId, pid}; `activate(w)` is what KWin's activateWindow does
# (sets activeWindow, emits windowActivated); `add(w)` is Workspace::addWaylandWindow at the
# default "Low" level (activate first, then windowAdded). `answer(gen, pids)` replies to the
# script's pending AgentPids poll; `fail()` drops it (a D-Bus error never calls back);
# `fire()` runs every started timer.
HARNESS = r"""
const { lanternAgentFocus } = require(process.argv[2]);
function signal() {
  const handlers = [];
  return { connect: (f) => handlers.push(f), emit: (...a) => handlers.forEach((f) => f(...a)) };
}
const log = [];
const windows = [];
const ws = {
  _active: null,
  windowActivated: signal(), windowAdded: signal(), windowRemoved: signal(),
  windowList: () => windows.slice(),
  get activeWindow() { return this._active; },
  set activeWindow(w) { log.push("set:" + (w ? w.internalId : "null")); activate(w); },
};
function activate(w) { ws._active = w; ws.windowActivated.emit(w); }
function win(id, pid) { return { internalId: id, pid: pid }; }
function add(w) { windows.push(w); activate(w); ws.windowAdded.emit(w); }
function remove(w) { windows.splice(windows.indexOf(w), 1); ws.windowRemoved.emit(w); }
const calls = [];
function callDBus(service, path, iface, method, arg, cb) { calls.push({ service, path, iface, method, arg, cb }); }
function answer(gen, pids) { const c = calls.shift(); c.cb(gen, pids); }
function fail() { calls.shift(); }
const timers = [];
function newTimer() {
  const t = { singleShot: false, interval: 0, running: false, timeout: signal(),
    start() { this.running = true; }, stop() { this.running = false; } };
  timers.push(t);
  return t;
}
function fire() { timers.filter((t) => t.running).forEach((t) => { t.running = false; t.timeout.emit(); }); }
const active = () => (ws.activeWindow ? ws.activeWindow.internalId : null);
const steps = JSON.parse(process.argv[3]);
const out = {};
const his = win("his", 100);
add(his);
let state = null;
const byId = { his };
for (const step of steps) {
  const [op, a, b] = step;
  if (op === "load") state = lanternAgentFocus(ws, callDBus, newTimer);
  else if (op === "answer") answer(a, b);
  else if (op === "fail") fail();
  else if (op === "fire") fire();
  else if (op === "add") { byId[a] = win(a, b); add(byId[a]); }
  else if (op === "click") activate(byId[a]);
  else if (op === "remove") remove(byId[a]);
  else if (op === "active") out[a] = active();
  else if (op === "calls") out[a] = calls.map((c) => [c.service, c.path, c.iface, c.method, c.arg]);
  else if (op === "polls") out[a] = state.polls;
  else throw new Error("unknown step " + op);
}
out.log = log;
console.log(JSON.stringify(out));
"""


@unittest.skipUnless(NODE, "node is not on PATH")
class KwinScriptTest(unittest.TestCase):
    def run_steps(self, steps):
        with tempfile.TemporaryDirectory() as tmp:
            harness = os.path.join(tmp, "harness.js")
            with open(harness, "w") as f:
                f.write(HARNESS)
            assert NODE is not None
            done = subprocess.run([NODE, harness, SCRIPT, json.dumps(steps)],
                                  capture_output=True, text=True, timeout=30)
        self.assertEqual(done.returncode, 0, done.stderr)
        return json.loads(done.stdout)

    def test_polls_lanternd_with_the_seen_generation(self):
        out = self.run_steps([["load"], ["calls", "first"], ["answer", "3", "4242"],
                              ["calls", "second"]])
        self.assertEqual(out["first"], [["@LANTERN_SERVICE@", "/dev/lantern/AgentFocus",
                                         "dev.lantern.AgentFocus", "AgentPids", ""]])
        self.assertEqual(out["second"][0][4], "3")

    def test_agent_window_gives_focus_back(self):
        out = self.run_steps([["load"], ["answer", "1", "4242"], ["add", "agent", 4242],
                              ["active", "after"]])
        self.assertEqual(out["after"], "his")
        self.assertEqual(out["log"], ["set:his"])

    def test_other_windows_keep_focus(self):
        # His own Lantern window (another pid), and any window while no agent pid is listed.
        out = self.run_steps([["load"], ["answer", "1", "4242,4243"], ["add", "mine", 5000],
                              ["active", "mine"], ["answer", "2", ""], ["add", "late", 4242],
                              ["active", "late"]])
        self.assertEqual(out["mine"], "mine")
        self.assertEqual(out["late"], "late")
        self.assertEqual(out["log"], [])

    def test_before_the_first_answer_nothing_is_touched(self):
        out = self.run_steps([["load"], ["add", "agent", 4242], ["active", "after"]])
        self.assertEqual(out["after"], "agent")

    def test_focus_goes_back_to_the_window_he_used_last(self):
        out = self.run_steps([["load"], ["answer", "1", "4242"], ["add", "other", 7],
                              ["click", "his"], ["add", "agent", 4242], ["active", "after"]])
        self.assertEqual(out["after"], "his")

    def test_no_previous_window_leaves_focus(self):
        out = self.run_steps([["load"], ["answer", "1", "4242"], ["remove", "his"],
                              ["add", "agent", 4242], ["active", "after"]])
        self.assertEqual(out["after"], "agent")

    def test_his_click_on_the_agent_window_later_keeps_focus(self):
        out = self.run_steps([["load"], ["answer", "1", "4242"], ["add", "agent", 4242],
                              ["click", "agent"], ["active", "after"]])
        self.assertEqual(out["after"], "agent")

    def test_lost_lanternd_forgets_its_windows_and_asks_again(self):
        out = self.run_steps([["load"], ["answer", "1", "4242"], ["fail"], ["fire"],
                              ["calls", "again"], ["polls", "polls"], ["add", "agent", 4242],
                              ["active", "after"]])
        self.assertEqual(out["again"][0][4], "")
        self.assertEqual(out["polls"], 3)
        self.assertEqual(out["after"], "agent")

    def test_answered_poll_stops_its_watchdog(self):
        out = self.run_steps([["load"], ["answer", "1", ""], ["fire"], ["polls", "polls"]])
        # The answered poll's watchdog was stopped; only the open poll's fired.
        self.assertEqual(out["polls"], 3)


class UninstallUnloadTest(unittest.TestCase):
    """`tools/build.py uninstall` drops a script a lanternd that died left in KWin (a stopped
    lanternd has unloaded its own) and the script file, with a fake `qdbus6` first on PATH."""

    def setUp(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location(
            "lantern_build", os.path.join(ROOT, "tools", "build.py"))
        assert spec is not None and spec.loader is not None
        self.build = importlib.util.module_from_spec(spec)
        # build.py reads PATH at import (absent under `env -i`).
        with unittest.mock.patch.dict(os.environ, {"PATH": os.environ.get("PATH", os.defpath)}):
            spec.loader.exec_module(self.build)
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.bin = os.path.join(self.tmp.name, "bin")
        self.runtime = os.path.join(self.tmp.name, "run")
        os.makedirs(self.bin)
        os.makedirs(os.path.join(self.runtime, "lantern"))
        self.calls = os.path.join(self.tmp.name, "calls")
        self.env = {"PATH": self.bin, "XDG_RUNTIME_DIR": self.runtime}

    def fake(self, name):
        path = os.path.join(self.bin, name)
        with open(path, "w") as f:
            f.write(f"#!/bin/sh\necho \"{name} $*\" >> '{self.calls}'\necho true\n")
        os.chmod(path, 0o755)

    def unload(self):
        printed = io.StringIO()
        with unittest.mock.patch.dict(os.environ, self.env, clear=True), \
                contextlib.redirect_stdout(printed):
            self.build.unload_kwin_script()
        return printed.getvalue()

    def test_unloads_the_script_and_removes_its_file(self):
        self.fake("qdbus6")
        script = os.path.join(self.runtime, "lantern", "kwin-agent-focus.js")
        with open(script, "w") as f:
            f.write("//")
        self.assertEqual(self.unload(), f"removed {script}\n")
        with open(self.calls) as f:
            self.assertEqual(f.read().splitlines(), [
                "qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "
                "lantern-agent-focus"])
        self.assertFalse(os.path.exists(script))
        # The rest of lanternd's runtime dir is left alone.
        self.assertTrue(os.path.isdir(os.path.join(self.runtime, "lantern")))

    def test_without_qdbus_or_runtime_dir_nothing_fails(self):
        self.unload()
        self.assertFalse(os.path.exists(self.calls))
        with unittest.mock.patch.dict(os.environ, {"PATH": self.bin}, clear=True):
            self.build.unload_kwin_script()

if __name__ == "__main__":
    unittest.main()
