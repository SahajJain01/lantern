#!/usr/bin/env python3
"""Ctrl-shortcut probe (HANDOFF field finding 3): which key encoding makes Ctrl shortcuts reach
the remote Windows session in Windows App (com.microsoft.rdc.androidx) on a Lantern display.

    python3 tools/key_probe.py --serial S [--display N] [--jar PATH] [--wait SEC] [--variants 0,1,2,3]
    python3 tools/key_probe.py --readout "<the line the probe left in the remote Notepad>" [--variants ...]

Without --readout it types, into the focused field of Windows App's Lantern display, a marker word
` v<k>` and then Ctrl+Backspace for each variant:

    v0 lantern-now  today's encoding (VIRTUAL_KEYBOARD, no scan code)
    v1 scan         VIRTUAL_KEYBOARD with the Linux scan code (Input.Policy.scanCode)
    v2 scan-dev0    scan code and deviceId 0
    v3 input-cmd    Android's own `input keycombination` (a reference)

then ` end`. A variant works when Ctrl+Backspace deleted its marker word, so `v<k>` is gone from
the readout; a variant whose result can't be told apart from a neighbour's reads "ambiguous" (re-run
it alone with --variants k). If `input keycombination` is missing (before Android 13) variant 3
(or `input` answers "Unknown command") is reported "not run" and the rest still finishes; with
nothing left to judge (e.g. --variants 3 there) the probe says "nothing to judge" and exits 1. The phone must be served by lanternd (the helper jar is found through `lantern
status`) and Windows App's window open. The tool reads nothing from the terminal; it prints the
steps, waits --wait seconds (default 5) and types. Every adb call names the serial and has a
timeout.
"""
import argparse
import json
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import time

RDC_PKG = "com.microsoft.rdc.androidx"
LANTERN = shutil.which("lantern") or str(Path.home() / ".local/bin/lantern")
NAMES = ["lantern-now", "scan", "scan-dev0", "input-cmd"]
ADB_TIMEOUT = 20
PROBE_TIMEOUT = 60


class Fail(Exception):
    pass


def rdc_display(dumpsys_text, pkg=RDC_PKG):
    """The number of the first `Display #N` section (N != 0) of `dumpsys activity activities`
    with a task line (`* Task{` or `* Hist`) naming `pkg`, or None. Other lines don't count: the
    global lines after the last section (`ResumedActivity:`, `topDisplayFocusedRootTask=Task{`)
    name the focused app whatever display it is on."""
    current = None
    for line in dumpsys_text.splitlines():
        m = re.match(r"\s*Display #(\d+)", line)
        if m:
            current = int(m.group(1))
            continue
        if current not in (None, 0) and re.match(r"\s*\* (Task\{|Hist\b)", line) and pkg in line:
            return current
    return None


def parse_variants(text):
    """`--variants`: comma-separated distinct variant numbers (0..3), returned sorted."""
    parts = text.split(",")
    if not all(re.fullmatch(r"[0-9]", p) and int(p) < len(NAMES) for p in parts):
        raise ValueError(f"--variants {text!r}: want a comma list of 0..{len(NAMES) - 1}")
    ks = [int(p) for p in parts]
    if len(set(ks)) != len(ks):
        raise ValueError(f"--variants {text!r}: a variant twice")
    return sorted(ks)


def verdict_detail(readout, variants=None):
    """{"v<k>": "works" | "fails" | "ambiguous"} for each variant k in `variants` (default all)
    from the probe's line in the remote Notepad; markers of other variants are ignored.

    A marker counts as present when a token starts with `v<k>` (a combo that typed a glyph after
    the digit left it standing). A combo that arrived as a plain Backspace deletes only the digit
    and leaves a bare `v` (a token `v` not followed by a letter or digit). Between two surviving
    markers, absent variants work when no bare `v` lies there, fail when there are at least as
    many bare `v`s as absent variants, and are otherwise ambiguous (not known to work). Raises
    ValueError if ` end` is missing (the probe didn't finish or the field lost focus), a marker
    appears twice or the markers are out of order."""
    ks = list(range(len(NAMES))) if variants is None else sorted(variants)
    tokens = readout.split()
    if "end" not in tokens:
        raise ValueError("no `end` in the readout: the probe did not finish or the field lost focus")
    tokens = tokens[:len(tokens) - 1 - tokens[::-1].index("end")]
    pos = {}
    bare = []
    for i, t in enumerate(tokens):
        m = re.match(r"v([0-9])", t)
        if m and int(m.group(1)) in ks:
            k = int(m.group(1))
            if k in pos:
                raise ValueError(f"marker v{k} appears twice")
            pos[k] = i
        elif re.match(r"v(?![0-9A-Za-z])", t):
            bare.append(i)
    present = sorted(pos)
    if [pos[k] for k in present] != sorted(pos.values()):
        raise ValueError("markers out of order")
    anchors = [(-1, -1)] + [(k, pos[k]) for k in present] + [(len(NAMES), len(tokens))]
    result = {f"v{k}": "fails" for k in ks}
    for (ka, pa), (kb, pb) in zip(anchors, anchors[1:]):
        absent = [k for k in ks if ka < k < kb]
        n_bare = sum(pa < i < pb for i in bare)
        state = "works" if n_bare == 0 else "fails" if n_bare >= len(absent) else "ambiguous"
        for k in absent:
            result[f"v{k}"] = state
    return result


def verdict(readout, variants=None):
    """{"v<k>": works} for each variant k in `variants` (default all): `verdict_detail` with only
    "works" counting as working (an ambiguous variant is not known to work)."""
    return {v: s == "works" for v, s in verdict_detail(readout, variants).items()}


def helper_jar(sha):
    """Where lanternd puts the helper jar with SHA-256 `sha` (session.rs `helper_remote`)."""
    if not re.fullmatch(r"[0-9a-f]{1,64}", sha or ""):
        raise Fail(f"helper sha {sha!r} from `lantern status` is not hex")
    return f"/data/local/tmp/lantern-helper-{sha}.jar"


def probe_command(jar, display, arg):
    """The `adb shell` command that runs KeyProbe on `display` with `arg` (`variants=...`/`end`)."""
    return (f"CLASSPATH={shlex.quote(jar)} app_process / dev.lantern.helper.KeyProbe"
            f" display={int(display)} {arg}")


def input_cmd_commands(display):
    """Variant 3: the marker ` v3` and Ctrl+Backspace through Android's `input` command."""
    d = int(display)
    return [f"input -d {d} keyevent KEYCODE_SPACE KEYCODE_V KEYCODE_3",
            f"input -d {d} keycombination KEYCODE_CTRL_LEFT KEYCODE_DEL"]


def _run(args, timeout):
    """(returncode, stdout, stderr) of `args`, killed after `timeout` seconds."""
    try:
        r = subprocess.run([str(a) for a in args], capture_output=True, text=True, timeout=timeout,
                           encoding="utf-8", errors="replace")
    except OSError as e:
        raise Fail(f"{args[0]}: {e}")
    except subprocess.TimeoutExpired:
        raise Fail(f"{' '.join(map(str, args[:5]))}: no answer within {timeout} s")
    return r.returncode, r.stdout, r.stderr


def steps(serial, display):
    return f"""\
Ctrl-shortcut probe on {serial}, display {display} (Windows App).
Before running this (it reads nothing from the terminal):
  1. Windows App's Lantern window is open and connected to the remote PC.
  2. Notepad is open in the remote session, the cursor on an empty line, with `start` typed.
  3. Don't type or click while the probe runs (a few seconds).
Afterwards, read the Notepad line and run:
  python3 tools/key_probe.py --readout "<the line>"
Legend (a variant works when its marker v<k> is gone; a bare `v` means a plain Backspace):
  v0 lantern-now  today's encoding (no scan code)
  v1 scan         scan code (Linux KEY_*), deviceId VIRTUAL_KEYBOARD
  v2 scan-dev0    scan code, deviceId 0
  v3 input-cmd    Android's `input keycombination` (reference)"""


def probe(serial, display, jar, wait, run, variants=tuple(range(len(NAMES)))):
    def adb_shell(cmd, timeout=ADB_TIMEOUT):
        return run(["adb", "-s", serial, "shell", cmd], timeout)

    if display is None:
        rc, out, err = run(["adb", "-s", serial, "shell", "dumpsys", "activity", "activities"],
                           ADB_TIMEOUT)
        if rc != 0:
            raise Fail(f"dumpsys activity activities -> {rc}: {err.strip()}")
        display = rdc_display(out, pkg=RDC_PKG)
        if display is None:
            raise Fail(f"{RDC_PKG} is on no Lantern display of {serial}; open its window, or pass"
                       " --display N")
    if jar is None:
        rc, out, err = run([LANTERN, "status"], 10)
        if rc != 0:
            raise Fail(f"lantern status -> {rc}: {err.strip()}")
        try:
            st = json.loads(out)
        except ValueError as e:
            raise Fail(f"lantern status: not JSON ({e})")
        if not st.get("helper"):
            raise Fail("lantern status names no helper (no live session); pass --jar PATH")
        jar = helper_jar(st["helper"])
        rc, _, _ = adb_shell(f"ls {shlex.quote(jar)}")
        if rc != 0:
            raise Fail(f"no {jar} on {serial}; pass --jar PATH")
    print(steps(serial, display))
    print(f"typing in {wait:g} s ...", flush=True)
    time.sleep(wait)

    judged = sorted(variants)
    ours = [k for k in judged if k < 3]
    if ours:
        rc, out, err = adb_shell(probe_command(jar, display, "variants=" + ",".join(map(str, ours))),
                                 PROBE_TIMEOUT)
        print(out.rstrip())
        if rc != 0 or "probe: done" not in out:
            raise Fail(f"KeyProbe -> {rc}: {err.strip()} (variant 3 and the end marker not typed)")
    if 3 in judged:
        for cmd in input_cmd_commands(display):
            rc, out, err = adb_shell(cmd)
            # Some `input` builds print "Unknown command" and still exit 0.
            if rc != 0 or "Unknown command" in out + err:
                # `input keycombination` needs Android 13; keep variants 0-2 and still type `end`.
                print(f"probe: variant 3 input-cmd not run ({cmd} -> {rc}: {err.strip() or out.strip()})")
                judged.remove(3)
                break
        else:
            print("probe: variant 3 input-cmd sent")
    rc, out, err = adb_shell(probe_command(jar, display, "end"), PROBE_TIMEOUT)
    print(out.rstrip())
    if rc != 0 or "probe: done" not in out:
        raise Fail(f"KeyProbe end -> {rc}: {err.strip()}")
    if not judged:
        raise Fail("nothing to judge: no variant ran (the Notepad line holds no result)")
    only = "" if judged == list(range(len(NAMES))) else " --variants " + ",".join(map(str, judged))
    print(f'Now read the Notepad line and run: python3 tools/key_probe.py --readout "<the line>"{only}')


def main(argv=None, run=_run):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--serial", help="the phone (required to probe)")
    ap.add_argument("--display", type=int, help="the Lantern display (default: Windows App's)")
    ap.add_argument("--jar", help="the helper jar on the phone (default: lantern status's)")
    ap.add_argument("--wait", type=float, default=5.0, help="seconds before typing (default 5)")
    ap.add_argument("--readout", help="the Notepad line after the probe: print the verdict")
    ap.add_argument("--variants", default="0,1,2,3",
                    help="the variants to type or judge, e.g. 1 or 0,1,2 (default 0,1,2,3)")
    a = ap.parse_args(argv)
    try:
        variants = parse_variants(a.variants)
        if a.readout is not None:
            v = verdict_detail(a.readout, variants)
            for k, name in enumerate(NAMES):
                state = v.get(f"v{k}", "not run")
                if state == "ambiguous":
                    state = f"ambiguous, re-run with variants={k} (--variants {k})"
                print(f"v{k} {name}: {state}")
            if any(re.match(r"v(?![0-9A-Za-z])", t) for t in a.readout.split()):
                print("note: a bare `v` means a combo arrived as a plain Backspace")
            return 0
        if not a.serial:
            raise Fail("name the phone: --serial S")
        if a.display is not None and a.display <= 0:
            raise Fail("--display must be a Lantern display (> 0)")
        probe(a.serial, a.display, a.jar, a.wait, run, variants)
        return 0
    except (Fail, ValueError) as e:
        print(f"key_probe: {e}")
        return 1


if __name__ == "__main__":
    sys.exit(main())
