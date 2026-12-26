#!/usr/bin/env python3
"""Self-tests of tools/key_probe.py's pure parts. No phone, adb or lanternd runs: the module's
subprocess module is replaced by one whose run/Popen fail the test, and the driver is exercised
through an injected fake runner.

    TMPDIR=$(mktemp -d) python3 -m unittest tools/test_key_probe.py -v
"""
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import types
import unittest

HERE = Path(__file__).resolve().parent


def _no_subprocess(*args, **kwargs):
    raise AssertionError(f"a self-test reached a subprocess: {args}")


def _load():
    spec = importlib.util.spec_from_file_location("key_probe", HERE / "key_probe.py")
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    proxy = types.ModuleType("subprocess")
    proxy.__dict__.update(subprocess.__dict__)
    for name in ("run", "Popen", "call", "check_call", "check_output", "getoutput",
                 "getstatusoutput"):
        setattr(proxy, name, _no_subprocess)
    setattr(mod, "subprocess", proxy)
    return mod


kp = _load()

# `dumpsys activity activities` on the Motorola with a Lantern session: the launcher on display 0,
# Windows App (work profile, user 10) on Lantern display 19, Settings on display 21.
DUMPSYS = """\
ACTIVITY MANAGER ACTIVITIES (dumpsys activity activities)
Display #0 (activities from top to bottom):
  * Task{6d2 #1 type=home A=10170:com.motorola.launcher3 U=0 visible=true mode=fullscreen}
    mResumedActivity: ActivityRecord{9f1 u0 com.motorola.launcher3/com.android.searchlauncher.SearchLauncher t1}
    * Hist  #0: ActivityRecord{9f1 u0 com.motorola.launcher3/com.android.searchlauncher.SearchLauncher t1}
Display #19 (activities from top to bottom):
  * Task{8a1 #88 type=standard A=1010235:com.microsoft.rdc.androidx U=10 visible=true mode=fullscreen}
    mResumedActivity: ActivityRecord{5aa u10 com.microsoft.rdc.androidx/com.microsoft.a3rdc.ui.activities.HomeActivity t88}
    * Hist  #0: ActivityRecord{5aa u10 com.microsoft.rdc.androidx/com.microsoft.a3rdc.ui.activities.HomeActivity t88}
Display #21 (activities from top to bottom):
  * Task{b02 #90 type=standard A=1000:com.android.settings U=0 visible=true mode=fullscreen}
    * Hist  #0: ActivityRecord{c11 u0 com.android.settings/.Settings t90}

  ResumedActivity: ActivityRecord{5aa u10 com.microsoft.rdc.androidx/com.microsoft.a3rdc.ui.activities.HomeActivity t88}
"""

RDC = "com.microsoft.rdc.androidx"

# Windows App on display 0 only (not opened through Lantern), Settings on Lantern display 21, and
# the global lines `dumpsys` prints after the last display section.
DUMPSYS_RDC_ON_0 = """\
ACTIVITY MANAGER ACTIVITIES (dumpsys activity activities)
Display #0 (activities from top to bottom):
  * Task{8a1 #88 type=standard A=1010235:com.microsoft.rdc.androidx U=10 visible=true mode=fullscreen}
    mResumedActivity: ActivityRecord{5aa u10 com.microsoft.rdc.androidx/com.microsoft.a3rdc.ui.activities.HomeActivity t88}
    * Hist  #0: ActivityRecord{5aa u10 com.microsoft.rdc.androidx/com.microsoft.a3rdc.ui.activities.HomeActivity t88}
Display #21 (activities from top to bottom):
  * Task{b02 #90 type=standard A=1000:com.android.settings U=0 visible=true mode=fullscreen}
    * Hist  #0: ActivityRecord{c11 u0 com.android.settings/.Settings t90}

  ResumedActivity: ActivityRecord{5aa u10 com.microsoft.rdc.androidx/com.microsoft.a3rdc.ui.activities.HomeActivity t88}
  topDisplayFocusedRootTask=Task{8a1 #88 type=standard A=1010235:com.microsoft.rdc.androidx U=10 visible=true mode=fullscreen}
"""


class Pure(unittest.TestCase):
    def test_rdc_display_finds_the_work_app(self):
        self.assertEqual(kp.rdc_display(DUMPSYS, pkg=RDC), 19)
        self.assertIsNone(kp.rdc_display(DUMPSYS, pkg="com.example.absent"))
        self.assertIsNone(kp.rdc_display("", pkg=RDC))
        # Only on display 0 (no Lantern window): no match.
        only0 = "Display #0 (activities from top to bottom):\n  * Task{1 #1 A=10:" + RDC + " U=10}\n"
        self.assertIsNone(kp.rdc_display(only0, pkg=RDC))
        # Settings is found on its own display, not on Windows App's.
        self.assertEqual(kp.rdc_display(DUMPSYS, pkg="com.android.settings"), 21)

    def test_rdc_display_ignores_global_lines_after_the_last_display(self):
        # Windows App only on display 0, Settings on Lantern display 21; the global lines after the
        # last section name Windows App but belong to no display.
        self.assertIsNone(kp.rdc_display(DUMPSYS_RDC_ON_0, pkg=RDC))
        self.assertEqual(kp.rdc_display(DUMPSYS_RDC_ON_0, pkg="com.android.settings"), 21)
        # Non-task lines inside a Lantern display's section don't count either.
        other = ("Display #21 (activities from top to bottom):\n"
                 "  * Task{b02 #90 A=1000:com.android.settings U=0}\n"
                 "    mLastPausedActivity: ActivityRecord{1 u10 " + RDC + "/.Home t5}\n")
        self.assertIsNone(kp.rdc_display(other, pkg=RDC))

    def test_verdict(self):
        v = kp.verdict("start v0 v3 end")
        self.assertEqual(v, {"v0": False, "v1": True, "v2": True, "v3": False})
        with self.assertRaises(ValueError):
            kp.verdict("start v0 v3")
        with self.assertRaises(ValueError):
            kp.verdict("start v0 v3 en")
        self.assertEqual(kp.verdict("start end"), {f"v{k}": True for k in range(4)})
        self.assertEqual(kp.verdict("start v0 v1 v2 v3 end"), {f"v{k}": False for k in range(4)})

    def test_verdict_plain_backspace_is_a_failure(self):
        # A combo that arrives as a plain Backspace deletes only the digit and leaves a bare `v`.
        self.assertEqual(kp.verdict("start v v1 v2 v3 end"),
                         {"v0": False, "v1": False, "v2": False, "v3": False})
        self.assertEqual(kp.verdict("start v0 v1 v v end"),
                         {"v0": False, "v1": False, "v2": False, "v3": False})
        # Two variants absent, one bare `v` between known anchors: which one deleted its word is
        # unknown, so neither counts as working.
        self.assertEqual(kp.verdict("start v0 v v3 end"),
                         {"v0": False, "v1": False, "v2": False, "v3": False})
        self.assertEqual(kp.verdict("start v v3 end"),
                         {"v0": False, "v1": False, "v2": False, "v3": False})
        # An absent variant next to an anchor with no bare `v` around still works.
        self.assertEqual(kp.verdict("start v0 v2 v3 end"),
                         {"v0": False, "v1": True, "v2": False, "v3": False})

    def test_verdict_marker_with_trailing_junk_is_present(self):
        # A combo that typed a glyph (or DEL) after the digit leaves its marker standing.
        self.assertEqual(kp.verdict("start v0\x7f v1 v2 v3 end"), {f"v{k}": False for k in range(4)})
        self.assertEqual(kp.verdict("start v0\u25a1 v2 v3 end"),
                         {"v0": False, "v1": True, "v2": False, "v3": False})
        # A bare `v` followed by a glyph is still a bare `v` (plain Backspace + junk).
        self.assertEqual(kp.verdict("start v\x7f v1 v2 v3 end"), {f"v{k}": False for k in range(4)})

    def test_verdict_detail_marks_ambiguous_gaps(self):
        d = kp.verdict_detail("start v0 v v3 end")
        self.assertEqual(d, {"v0": "fails", "v1": "ambiguous", "v2": "ambiguous", "v3": "fails"})
        # As many bare `v`s as absent variants: every one of them failed for sure.
        self.assertEqual(kp.verdict_detail("start v v1 v2 v3 end")["v0"], "fails")
        self.assertEqual(kp.verdict_detail("start v0 v v v3 end"),
                         {"v0": "fails", "v1": "fails", "v2": "fails", "v3": "fails"})
        self.assertEqual(kp.verdict_detail("start v0 v2 v3 end")["v1"], "works")

    def test_verdict_over_a_subset_of_variants(self):
        # Only the listed variants were typed (or judged); any other marker is ignored.
        self.assertEqual(kp.verdict("start end", variants=[1]), {"v1": True})
        self.assertEqual(kp.verdict("start v1 end", variants=[1]), {"v1": False})
        self.assertEqual(kp.verdict("start v0 v3 end", variants=[0, 1, 2]),
                         {"v0": False, "v1": True, "v2": True})
        self.assertEqual(kp.verdict_detail("start v end", variants=[2]), {"v2": "fails"})
        self.assertEqual(kp.parse_variants("0,1,2"), [0, 1, 2])
        self.assertEqual(kp.parse_variants("3,1"), [1, 3])
        for bad in ("", "4", "1,1", "a", "0,,1"):
            with self.assertRaises(ValueError):
                kp.parse_variants(bad)

    def test_no_stdin_reads(self):
        src = (HERE / "key_probe.py").read_text()
        self.assertNotIn("input(", src)
        self.assertNotIn("stdin", src)

    def test_probe_command(self):
        self.assertEqual(
            kp.probe_command("/data/local/tmp/lantern-helper-ab.jar", 19, "variants=0,1,2"),
            "CLASSPATH=/data/local/tmp/lantern-helper-ab.jar app_process / dev.lantern.helper.KeyProbe"
            " display=19 variants=0,1,2")
        self.assertEqual(kp.input_cmd_commands(19), [
            "input -d 19 keyevent KEYCODE_SPACE KEYCODE_V KEYCODE_3",
            "input -d 19 keycombination KEYCODE_CTRL_LEFT KEYCODE_DEL",
        ])
        self.assertEqual(kp.helper_jar("abc123"), "/data/local/tmp/lantern-helper-abc123.jar")

    def test_jar_shas_must_be_hex(self):
        with self.assertRaises(kp.Fail):
            kp.helper_jar("abc; rm -rf /")
        with self.assertRaises(kp.Fail):
            kp.helper_jar("")


class FakeRunner:
    """Records every command; answers adb shell dumpsys, ls and lantern status."""

    def __init__(self, status=None, probe_rc=0, ls_rc=0, combo_rc=0, combo_out=""):
        self.calls = []
        self.combo_rc = combo_rc
        self.combo_out = combo_out
        self.status = status if status is not None else {"state": "ready", "helper": "ab12"}
        self.probe_rc = probe_rc
        self.ls_rc = ls_rc

    def __call__(self, args, timeout):
        self.calls.append((list(args), timeout))
        if args[:1] == [kp.LANTERN]:
            return 0, json.dumps(self.status), ""
        if args[0] != "adb":
            raise AssertionError(f"unexpected command {args}")
        cmd = args[4] if len(args) > 4 else ""
        if args[4:6] == ["dumpsys", "activity"]:
            return 0, DUMPSYS, ""
        if cmd.startswith("ls "):
            return self.ls_rc, "", ""
        if "KeyProbe" in cmd:
            if self.probe_rc:
                return self.probe_rc, "probe: not bound to display 19\n", ""
            return 0, "probe: done\n", ""
        if "keycombination" in cmd and self.combo_rc:
            return self.combo_rc, "", "Error: Unknown command: keycombination"
        if "keycombination" in cmd and self.combo_out:
            return 0, self.combo_out, ""
        return 0, "", ""


class Driver(unittest.TestCase):
    def _main(self, argv, runner):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = kp.main(argv + ["--wait", "0"], run=runner)
        return rc, out.getvalue()

    def test_probe_sequence(self):
        r = FakeRunner()
        rc, out = self._main(["--serial", "ZD222LMDFV"], r)
        self.assertEqual(rc, 0, out)
        adb = [c for c, _ in r.calls if c[0] == "adb"]
        for c, timeout in r.calls:
            self.assertTrue(timeout and timeout > 0, c)
        for c in adb:
            self.assertEqual(c[1:3], ["-s", "ZD222LMDFV"], c)
        shells = [c[4] for c in adb if c[3] == "shell" and len(c) == 5]
        jar = "/data/local/tmp/lantern-helper-ab12.jar"
        self.assertEqual(shells[-4:], [
            kp.probe_command(jar, 19, "variants=0,1,2"),
            "input -d 19 keyevent KEYCODE_SPACE KEYCODE_V KEYCODE_3",
            "input -d 19 keycombination KEYCODE_CTRL_LEFT KEYCODE_DEL",
            kp.probe_command(jar, 19, "end"),
        ])
        self.assertIn("lantern-now", out)
        self.assertIn("--readout", out)

    def test_explicit_display_and_jar_skip_the_lookups(self):
        r = FakeRunner()
        rc, out = self._main(["--serial", "S1", "--display", "7", "--jar", "/data/local/tmp/x.jar"], r)
        self.assertEqual(rc, 0, out)
        self.assertFalse([c for c, _ in r.calls if c[0] == kp.LANTERN], "status read")
        self.assertFalse([c for c, _ in r.calls if "dumpsys" in c], "dumpsys read")
        self.assertIn(kp.probe_command("/data/local/tmp/x.jar", 7, "end"), [c[-1] for c, _ in r.calls])

    def test_bind_failure_stops_before_the_reference(self):
        r = FakeRunner(probe_rc=2)
        rc, out = self._main(["--serial", "S1", "--display", "19", "--jar", "/data/local/tmp/x.jar"], r)
        self.assertNotEqual(rc, 0)
        self.assertIn("not bound to display 19", out)
        self.assertFalse([c for c, _ in r.calls if c[-1].startswith("input ")], "input ran")

    def test_missing_jar_fails(self):
        r = FakeRunner(ls_rc=1)
        rc, out = self._main(["--serial", "S1", "--display", "19"], r)
        self.assertNotEqual(rc, 0)
        self.assertIn("--jar", out)
        self.assertFalse([c for c, _ in r.calls if "KeyProbe" in c[-1]], "probe ran")

    def test_no_helper_in_status_fails(self):
        r = FakeRunner(status={"state": "idle"})
        rc, out = self._main(["--serial", "S1", "--display", "19"], r)
        self.assertNotEqual(rc, 0)
        self.assertFalse([c for c, _ in r.calls if "KeyProbe" in c[-1]], "probe ran")

    def test_no_rdc_display_fails(self):
        r = FakeRunner()
        r_dump = DUMPSYS.replace(RDC, "com.example.other")
        orig = r.__call__

        def runner(args, timeout):
            rc, out, err = orig(args, timeout)
            return rc, (r_dump if "dumpsys" in args else out), err
        rc, out = self._main(["--serial", "S1", "--jar", "/data/local/tmp/x.jar"], runner)
        self.assertNotEqual(rc, 0)
        self.assertIn("--display", out)

    def test_readout_prints_one_line_per_variant(self):
        r = FakeRunner()
        rc, out = self._main(["--readout", "start v0 v3 end"], r)
        self.assertEqual(rc, 0)
        self.assertEqual(r.calls, [])
        lines = [ln for ln in out.splitlines() if ln.startswith("v")]
        self.assertEqual(lines, [
            "v0 lantern-now: fails",
            "v1 scan: works",
            "v2 scan-dev0: works",
            "v3 input-cmd: fails",
        ])

    def test_missing_keycombination_still_types_end(self):
        r = FakeRunner(combo_rc=1)
        rc, out = self._main(["--serial", "S1", "--display", "19", "--jar", "/data/local/tmp/x.jar"], r)
        self.assertEqual(rc, 0, out)
        self.assertEqual(r.calls[-1][0][-1], kp.probe_command("/data/local/tmp/x.jar", 19, "end"))
        self.assertIn("variant 3 input-cmd not run", out)
        self.assertIn("--variants 0,1,2", out)

    def test_unknown_command_with_exit_0_is_not_run(self):
        # Some `input` builds print the error and still exit 0.
        r = FakeRunner(combo_out="Error: Unknown command: keycombination\n")
        rc, out = self._main(["--serial", "S1", "--display", "19", "--jar", "/data/local/tmp/x.jar"], r)
        self.assertEqual(rc, 0, out)
        self.assertIn("variant 3 input-cmd not run", out)
        self.assertNotIn("variant 3 input-cmd sent", out)
        self.assertIn("--variants 0,1,2", out)
        self.assertEqual(r.calls[-1][0][-1], kp.probe_command("/data/local/tmp/x.jar", 19, "end"))

    def test_nothing_left_to_judge(self):
        r = FakeRunner(combo_rc=1)
        rc, out = self._main(["--serial", "S1", "--display", "19", "--jar", "/data/local/tmp/x.jar",
                              "--variants", "3"], r)
        self.assertNotEqual(rc, 0, out)
        self.assertIn("variant 3 input-cmd not run", out)
        self.assertIn("nothing to judge", out)
        self.assertNotIn("--readout", out.split("variant 3 input-cmd not run")[1])
        self.assertNotIn("--variants \n", out + "\n")
        self.assertNotRegex(out, r"--variants\s*$")
        # `end` is still typed so the Notepad line is complete.
        self.assertEqual(r.calls[-1][0][-1], kp.probe_command("/data/local/tmp/x.jar", 19, "end"))

    def test_serial_is_required(self):
        r = FakeRunner()
        old = os.environ.get("LANTERN_SERIAL")
        os.environ["LANTERN_SERIAL"] = "S1"
        try:
            rc, out = self._main(["--display", "19", "--jar", "/data/local/tmp/x.jar"], r)
        finally:
            if old is None:
                del os.environ["LANTERN_SERIAL"]
            else:
                os.environ["LANTERN_SERIAL"] = old
        self.assertNotEqual(rc, 0)
        self.assertIn("--serial", out)
        self.assertEqual(r.calls, [])

    def test_variants_subset(self):
        r = FakeRunner()
        rc, out = self._main(["--serial", "S1", "--display", "19", "--jar", "/data/local/tmp/x.jar",
                              "--variants", "1"], r)
        self.assertEqual(rc, 0, out)
        shells = [c[-1] for c, _ in r.calls]
        self.assertEqual(shells, [kp.probe_command("/data/local/tmp/x.jar", 19, "variants=1"),
                                  kp.probe_command("/data/local/tmp/x.jar", 19, "end")])
        self.assertIn("--variants 1", out)
        r = FakeRunner()
        rc, out = self._main(["--serial", "S1", "--display", "19", "--jar", "/data/local/tmp/x.jar",
                              "--variants", "3"], r)
        self.assertEqual(rc, 0, out)
        self.assertFalse([c for c, _ in r.calls if "variants=" in c[-1]], "KeyProbe variants ran")
        self.assertEqual(sum("input -d 19" in c[-1] for c, _ in r.calls), 2)

    def test_readout_ambiguous_and_not_run(self):
        rc, out = self._main(["--readout", "start v0 v v3 end"], FakeRunner())
        self.assertEqual(rc, 0)
        self.assertIn("v1 scan: ambiguous, re-run with variants=1", out)
        self.assertIn("v2 scan-dev0: ambiguous, re-run with variants=2", out)
        rc, out = self._main(["--readout", "start v0 v3 end", "--variants", "0,1,2"], FakeRunner())
        self.assertEqual(rc, 0)
        self.assertIn("v3 input-cmd: not run", out)
        self.assertIn("v1 scan: works", out)

    def test_readout_without_end_fails(self):
        rc, out = self._main(["--readout", "start v0"], FakeRunner())
        self.assertNotEqual(rc, 0)
        self.assertIn("end", out)


if __name__ == "__main__":
    unittest.main()
