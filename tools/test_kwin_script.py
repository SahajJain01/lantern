#!/usr/bin/env python3
"""Self-tests of Lantern's KWin script (`host/lantern/assets/kwin-agent-focus.js`, item 48) under
node with a fake KWin `workspace`, `callDBus` and `QTimer`: only a window whose pid lanternd
lists as an agent's gives focus back; every other window keeps what KWin gave it.

Also `tools/build.py uninstall`'s unload of that script (with a fake `qdbus6`).

Run: python3 -m unittest tools/test_kwin_script.py -v

node is found on PATH, then at `$LANTERN_NODE` (node is not on the system PATH on Sahaj's PC: the
gate runs with `LANTERN_NODE` set). Without node the script's tests are skipped and one line
`KWIN SCRIPT TESTS SKIPPED: node not found` goes to stderr; with `LANTERN_REQUIRE_NODE=1` they fail
instead.
"""

import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import unittest.mock

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCRIPT = os.path.join(ROOT, "host", "lantern", "assets", "kwin-agent-focus.js")
SKIPPED_LINE = "KWIN SCRIPT TESTS SKIPPED: node not found"


def find_node():
    """node on PATH, else `$LANTERN_NODE` if that is an executable file; else None."""
    found = shutil.which("node")
    if found:
        return found
    named = os.environ.get("LANTERN_NODE", "")
    if named and os.path.isfile(named) and os.access(named, os.X_OK):
        return named
    return None


NODE = find_node()
REQUIRE_NODE = os.environ.get("LANTERN_REQUIRE_NODE") == "1"
_skip_announced = False

# A fake KWin: windows are {internalId, pid}; `activate(w)` is what KWin's activateWindow does
# (sets activeWindow, emits windowActivated); `add(w)` is Workspace::addWaylandWindow at the
# default "Low" level (activate first, then windowAdded). `answer(gen, pids)` replies to the
# script's pending AgentPids poll; `fail()` drops it (a D-Bus error never calls back);
# `fire()` runs every started timer. With "fresh" as the third argument the fake hands the script a
# new wrapper object for a window at every access (activeWindow, windowList, each signal), as a
# KWin may: the script must compare windows by internalId, never by identity.
HARNESS = r"""
const { lanternAgentFocus } = require(process.argv[2]);
const FRESH = process.argv[4] === "fresh";
const everyWindow = {};
const view = (w) => (FRESH && w ? { internalId: w.internalId, pid: w.pid } : w);
const real = (w) => (w ? everyWindow[w.internalId] : w);
function signal() {
  const handlers = [];
  return { connect: (f) => handlers.push(f), emit: (...a) => handlers.forEach((f) => f(...a)) };
}
const log = [];
const windows = [];
const ws = {
  _active: null,
  windowActivated: signal(), windowAdded: signal(), windowRemoved: signal(),
  windowList: () => windows.map(view),
  get activeWindow() { return view(this._active); },
  set activeWindow(w) { log.push("set:" + (w ? w.internalId : "null")); activate(real(w)); },
};
// KWin's setActiveWindow returns early (no windowActivated) for the window already active.
function activate(w) { if (ws._active === w) return; ws._active = w; ws.windowActivated.emit(view(w)); }
function win(id, pid) { const w = { internalId: id, pid: pid }; everyWindow[id] = w; return w; }
function add(w) { windows.push(w); activate(w); ws.windowAdded.emit(view(w)); }
function remove(w) { windows.splice(windows.indexOf(w), 1); ws.windowRemoved.emit(view(w)); }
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
  else if (op === "timers") out[a] = timers.map((t) => t.running);
  else throw new Error("unknown step " + op);
}
out.log = log;
console.log(JSON.stringify(out));
"""


class KwinScriptTest(unittest.TestCase):
    # The fake KWin hands out new wrapper objects per access (KwinScriptFreshWrappersTest).
    fresh = False

    def setUp(self):
        global _skip_announced
        if NODE is not None:
            return
        if REQUIRE_NODE:
            self.fail("node not found (PATH, then $LANTERN_NODE) and LANTERN_REQUIRE_NODE=1")
        if not _skip_announced:
            _skip_announced = True
            print(SKIPPED_LINE, file=sys.stderr, flush=True)
        self.skipTest("node not found (PATH, then $LANTERN_NODE)")

    def run_steps(self, steps):
        with tempfile.TemporaryDirectory() as tmp:
            harness = os.path.join(tmp, "harness.js")
            with open(harness, "w") as f:
                f.write(HARNESS)
            assert NODE is not None
            args = [NODE, harness, SCRIPT, json.dumps(steps)]
            if self.fresh:
                args.append("fresh")
            done = subprocess.run(args, capture_output=True, text=True, timeout=30)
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

    def test_his_window_that_mapped_after_the_load_gets_focus_back(self):
        # Fix 7 (item 50 run 1): his new Lantern window took focus by mapping (KWin activates
        # it before windowAdded) after the script was loaded; making it active again is a no-op
        # for KWin (no windowActivated). The agent's window hands focus to it, not to the window
        # he had before it.
        out = self.run_steps([["load"], ["answer", "1", "4242"], ["add", "mine", 5000],
                              ["click", "mine"], ["add", "agent", 4242], ["active", "after"]])
        self.assertEqual(out["after"], "mine")
        self.assertEqual(out["log"], ["set:mine"])

    def test_a_second_agent_window_never_hands_focus_to_the_first(self):
        # An agent window activated while it was being added is never the hand-back target,
        # also when its pid is listed only for that open.
        out = self.run_steps([["load"], ["answer", "1", "4242"], ["add", "agent", 4242],
                              ["answer", "2", "4242,4243"], ["add", "agent2", 4243],
                              ["active", "after"]])
        self.assertEqual(out["after"], "his")
        self.assertEqual(out["log"], ["set:his", "set:his"])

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
        out = self.run_steps([["load"], ["answer", "1", ""], ["timers", "running"],
                              ["fire"], ["polls", "polls"]])
        # The answered poll's watchdog was stopped; only the open poll's is running (and fires).
        self.assertEqual(out["running"], [False, True])
        self.assertEqual(out["polls"], 3)


class KwinScriptFreshWrappersTest(KwinScriptTest):
    """Every script test again, with a KWin that returns a new wrapper object for the same window
    at each access: the script compares windows by internalId, not by `===`."""
    fresh = True


class NodeGateTest(unittest.TestCase):
    """How KwinScriptTest finds node, and what it does without it (runs this file in a child
    with a PATH that has no node)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.empty = os.path.join(self.tmp.name, "bin")
        os.makedirs(self.empty)

    def child(self, **env):
        # Under `env -i` sys.executable is empty (python found itself through no PATH).
        python = sys.executable or shutil.which("python3", path=os.defpath)
        assert python
        return subprocess.run(
            [python, os.path.abspath(__file__), "KwinScriptTest"],
            env={"PATH": self.empty, **env}, capture_output=True, text=True, timeout=300)

    def test_without_node_one_loud_line_and_skips(self):
        done = self.child(LANTERN_NODE=os.path.join(self.tmp.name, "missing"))
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(done.stderr.count(SKIPPED_LINE), 1, done.stderr)
        self.assertIn("skipped=", done.stderr)

    def test_without_node_required_fails(self):
        done = self.child(LANTERN_REQUIRE_NODE="1")
        self.assertNotEqual(done.returncode, 0, done.stderr)
        self.assertIn("LANTERN_REQUIRE_NODE=1", done.stderr)
        self.assertIn("FAILED", done.stderr)

    @unittest.skipUnless(NODE, "needs node to hand the child through LANTERN_NODE")
    def test_lantern_node_is_used_when_node_is_not_on_path(self):
        done = self.child(LANTERN_NODE=NODE, LANTERN_REQUIRE_NODE="1")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertNotIn(SKIPPED_LINE, done.stderr)
        self.assertNotIn("skipped", done.stderr)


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
