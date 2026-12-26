#!/usr/bin/env python3
"""Self-tests of tools/audio_leak.py. No sound is played or recorded and no PipeWire module is
loaded: `pw-cat`, `pipewire` and `pactl` are fakes (Python scripts started under this process's
own interpreter) in a scratch dir that comes first on PATH, followed by a tripwire dir (recorders
that exit 97 and run nothing) before /usr/bin. The fake `pw-cat --record` emits prepared
recordings `rec.1`, `rec.2`, ... in the order the tool records.

    TMPDIR=$(mktemp -d) python3 -m unittest tools/test_audio_leak.py -v
"""
import array
import contextlib
import importlib.util
import io
import math
import os
from pathlib import Path
import random
import re
import shutil
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
ECHO_RS = HERE.parent / "host/lantern/src/audio/echo.rs"
# The fakes' interpreter: this process's own binary. Not sys.executable: Python started without
# PATH (`env -i python3 ...`) leaves that empty, and an empty `#!` line can't start.
PYTHON = os.path.realpath("/proc/self/exe")


def _load():
    spec = importlib.util.spec_from_file_location("audio_leak", HERE / "audio_leak.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


al = _load()

# The tripwire: every PC audio tool the tool could reach, as a recorder that fails (exit 97).
TRIP_TOOLS = ("pw-cat", "pw-play", "pw-record", "pipewire", "pactl", "pw-link", "pw-cli",
              "wpctl", "paplay", "parecord", "parec", "aplay", "arecord", "python3", "python")
TRIP = ""
TRIP_EXIT = 97


def trip_hits():
    f = Path(TRIP) / "hits.log"
    return f.read_text().splitlines() if f.exists() else []


def setUpModule():
    global TRIP
    TRIP = tempfile.mkdtemp(prefix="leak-tripwire-")
    for tool in TRIP_TOOLS:
        f = Path(TRIP) / tool
        f.write_text(f"#!/bin/sh\nprintf '%s\\n' \"{tool} $*\" >> '{TRIP}/hits.log'\n"
                     f"exit {TRIP_EXIT}\n")
        f.chmod(0o755)


def tearDownModule():
    hits = trip_hits()
    shutil.rmtree(TRIP, ignore_errors=True)
    if hits:
        raise AssertionError(f"a self-test reached the tripwire: {hits}")


FAKE_PW_CAT = '''#!{python}
import os, sys, time
d = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(d, "pids"), "a") as f:
    f.write(f"{{os.getpid()}}\\n")
with open(os.path.join(d, "pw-cat.argv"), "a") as f:
    f.write(" ".join(sys.argv[1:]) + "\\n")
if "--playback" in sys.argv:
    sys.stdin.buffer.read()
    with open(os.path.join(d, "played"), "a") as f:
        f.write("1\\n")
    sys.exit(0)
n = 1
while True:
    try:
        os.mkdir(os.path.join(d, f"rec-seq.{{n}}"))
        break
    except FileExistsError:
        n += 1
rec = os.path.join(d, f"rec.{{n}}")
if os.path.exists(rec):
    with open(rec, "rb") as f:
        sys.stdout.buffer.write(f.read())
    sys.stdout.buffer.flush()
time.sleep(60)
'''

FAKE_PIPEWIRE = '''#!{python}
import os, shutil, sys, time
d = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(d, "pids"), "a") as f:
    f.write(f"{{os.getpid()}}\\n")
with open(os.path.join(d, "pipewire.argv"), "a") as f:
    f.write(" ".join(sys.argv[1:]) + "\\n")
if sys.argv[1:2] == ["-c"]:
    shutil.copy(sys.argv[2], os.path.join(d, "conf-seen"))
    os.chmod(os.path.join(d, "conf-seen"), 0o600)
    with open(os.path.join(d, "conf-mode"), "w") as f:
        f.write(oct(os.stat(sys.argv[2]).st_mode & 0o777))
if not os.path.exists(os.path.join(d, "no-ec")):
    open(os.path.join(d, "pipewire-up"), "w").close()
time.sleep(60)
'''

FAKE_PACTL = '''#!{python}
import os, sys
d = os.path.dirname(os.path.abspath(__file__))
args = sys.argv[1:]
with open(os.path.join(d, "pactl.argv"), "a") as f:
    f.write(" ".join(args) + "\\n")
def show(name):
    p = os.path.join(d, name)
    if os.path.exists(p):
        with open(p) as f:
            sys.stdout.write(f.read())
if args == ["get-default-source"]:
    if not os.path.exists(os.path.join(d, "default-source")):
        sys.exit(1)
    show("default-source")
elif args == ["list", "short", "sources"]:
    print("51\\talsa_input.pci-fake-device.analog-stereo\\tPipeWire\\ts16le 2ch 48000Hz\\tRUNNING")
    if os.path.exists(os.path.join(d, "pipewire-up")) or os.path.exists(os.path.join(d, "ec-listed")):
        print("57\\tlantern.echo-cancel.source\\tPipeWire\\tfloat32le 2ch 48000Hz\\tRUNNING")
elif args == ["list", "sink-inputs"]:
    show("sink-inputs")
elif args == ["list", "source-outputs"]:
    show("source-outputs")
else:
    sys.exit(1)
'''

DEVICE = "alsa_input.pci-fake-device.analog-stereo"


def alive(pid):
    try:
        stat = Path(f"/proc/{pid}/stat").read_text()
    except OSError:
        return False
    return not stat.rsplit(")", 1)[1].split()[0] in ("Z", "X")


_recs = {}


def recording(tones=(), noise_dbfs=-90.0, seed=1):
    """TONE_SECS of s16le stereo: sines (hz, dBFS) plus noise at `noise_dbfs` (RMS)."""
    key = (tuple(tones), noise_dbfs, seed)
    if key not in _recs:
        rng = random.Random(seed)
        # Uniform noise with the RMS of `noise_dbfs` (cheaper than gaussian, same level).
        half = 10 ** (noise_dbfs / 20) * 32768 * math.sqrt(3)
        parts = [(2 * math.pi * hz / al.RATE, 10 ** (db / 20) * 32768) for hz, db in tones]
        samples = array.array("h")
        for i in range(al.RATE * al.TONE_SECS):
            v = rng.uniform(-half, half)
            for w, a in parts:
                v += a * math.sin(w * i)
            v = max(-32768, min(32767, int(round(v))))
            samples.append(v)
            samples.append(v)
        if sys.byteorder != "little":
            samples.byteswap()
        _recs[key] = samples.tobytes()
    return _recs[key]


class World:
    """A scratch dir with the fakes, first on PATH (then the tripwire, then the system); the
    tool's waits patched short; stdout captured; stdin closed."""

    def __init__(self, recs=(), default=DEVICE + "\n", no_ec=False, sink_inputs="",
                 source_outputs="", ec_listed=False):
        self.dir = Path(tempfile.mkdtemp(prefix="leak-fakes-"))
        for name, text in (("pw-cat", FAKE_PW_CAT), ("pipewire", FAKE_PIPEWIRE),
                           ("pactl", FAKE_PACTL)):
            f = self.dir / name
            f.write_text(text.format(python=PYTHON))
            f.chmod(0o755)
        for n, rec in enumerate(recs, 1):
            (self.dir / f"rec.{n}").write_bytes(rec)
        if default is not None:
            (self.dir / "default-source").write_text(default)
        if no_ec:
            (self.dir / "no-ec").write_text("")
        if ec_listed:  # a canceller source someone else runs
            (self.dir / "ec-listed").write_text("")
        (self.dir / "sink-inputs").write_text(sink_inputs)
        (self.dir / "source-outputs").write_text(source_outputs)
        self.waits = []
        self.out = io.StringIO()
        self.hits_before = len(trip_hits())

    def __enter__(self):
        assert os.path.isabs(PYTHON) and len(PYTHON) < 200, PYTHON
        self.saved = {k: getattr(al, k) for k in ("sleep", "EC_READY", "RECORD_LIMIT", "PROG")}
        self.saved_path = os.environ.get("PATH")
        self.saved_stdin = sys.stdin
        os.environ["PATH"] = self.path()
        al.PROG = dict(al.PROG)
        al.sleep = self.wait
        al.EC_READY = 0.3
        al.RECORD_LIMIT = 2.0  # the fakes answer at once; only the no-data cases wait it out
        closed = io.StringIO()
        closed.close()  # any read raises
        sys.stdin = closed
        return self

    def path(self):
        return ":".join((str(self.dir), TRIP, "/usr/bin", "/bin"))

    def wait(self, secs):
        """The tool's settle wait: records what had happened by then."""
        started = [n for n in ("pw-cat.argv", "pipewire.argv", "pactl.argv", "pids")
                   if (self.dir / n).exists()]
        self.waits.append((secs, started, self.out.getvalue()))

    def run(self, *argv):
        with contextlib.redirect_stdout(self.out):
            code = al.main(["measure", *argv])
        return code

    def lines(self):
        return self.out.getvalue().splitlines()

    def pids(self):
        f = self.dir / "pids"
        return [int(p) for p in f.read_text().split()] if f.exists() else []

    def read(self, name):
        f = self.dir / name
        return f.read_text() if f.exists() else None

    def __exit__(self, *exc):
        for k, v in self.saved.items():
            setattr(al, k, v)
        sys.stdin = self.saved_stdin
        if self.saved_path is None:
            os.environ.pop("PATH", None)
        else:
            os.environ["PATH"] = self.saved_path
        left = [p for p in self.pids() if alive(p)]
        for p in left:
            os.kill(p, 9)
        hits = trip_hits()[self.hits_before:]
        shutil.rmtree(self.dir, ignore_errors=True)
        if exc[0] is None:
            assert not left, f"fakes left running: {left}"
            assert not hits, f"reached the tripwire: {hits}"
        return False


def silence(seed=1):
    return recording((), seed=seed)


def leak_recs(with_1k, with_3k):
    """floor, without 1k / 3k at -40 dBFS, with 1k / 3k at the given dBFS."""
    return (silence(), recording([(1000, -40.0)], seed=2), recording([(3000, -40.0)], seed=3),
            recording([(1000, with_1k)], seed=4), recording([(3000, with_3k)], seed=5))


LINE = re.compile(r"^tone=(\d+) leak_without=(-?\d+\.\d) leak_with=(-?\d+\.\d|-) "
                  r"reduction=(-?\d+\.\d|-) floor=(-?\d+\.\d)( floor_limited=1)?$")


def tone_lines(lines):
    return {int(m.group(1)): m.groups()[1:] for m in map(LINE.match, lines) if m}


class ToneTest(unittest.TestCase):
    def test_tone_dbfs(self):
        n = al.RATE * 2
        w = 2 * math.pi * 1000 / al.RATE
        a = 10 ** (-20 / 20) * 32768
        sine = [int(round(a * math.sin(w * i))) for i in range(n)]
        self.assertAlmostEqual(al.tone_dbfs(sine, 1000), -20.0, delta=0.1)
        rng = random.Random(7)
        a60 = 10 ** (-60 / 20) * 32768
        s90 = 10 ** (-90 / 20) * 32768
        quiet = [int(round(a60 * math.sin(w * i) + rng.gauss(0, s90))) for i in range(n)]
        self.assertAlmostEqual(al.tone_dbfs(quiet, 1000), -60.0, delta=0.5)
        # And through the tool's own s16le stereo decoding.
        stereo = array.array("h", [v for v in sine for _ in (0, 1)])
        if sys.byteorder != "little":
            stereo.byteswap()
        self.assertAlmostEqual(al.tone_dbfs(al.mono(stereo.tobytes()), 1000), -20.0, delta=0.1)

    def test_conf_matches_lanternd(self):
        text = ECHO_RS.read_text()
        start = text.index("// BEGIN ECHO CONF\n") + len("// BEGIN ECHO CONF\n")
        end = text.index("// END ECHO CONF", start)
        self.assertEqual(al.CONF, text[start:end])
        self.assertIn(al.EC_SOURCE, al.CONF)


class MeasureTest(unittest.TestCase):
    def test_verdicts(self):
        cases = (
            ("PASS", leak_recs(-60.0, -58.0), {}, 0, (20.0, 18.0)),
            ("FAIL", leak_recs(-60.0, -52.0), {}, 1, (20.0, 12.0)),
            ("CANNOT_START", leak_recs(-60.0, -58.0)[:3], {"no_ec": True}, 3, None),
            ("NO_LEAK", (silence(), silence(), silence(), silence(), silence()), {}, 5, None),
        )
        for verdict, recs, kw, code, reductions in cases:
            with self.subTest(verdict), World(recs=recs, **kw) as w:
                self.assertEqual(w.run(), code, w.out.getvalue())
                lines = w.lines()
                self.assertEqual(lines[-1], verdict, lines)
                tones = tone_lines(lines)
                self.assertEqual(sorted(tones), [1000, 3000], lines)
                if reductions:
                    for hz, want in zip((1000, 3000), reductions):
                        self.assertAlmostEqual(float(tones[hz][2]), want, delta=0.5)
                        self.assertAlmostEqual(float(tones[hz][0]), -40.0, delta=0.5)
                    # The canceller ran with lanternd's conf, mode 0600, and was recorded.
                    self.assertEqual(w.read("conf-seen"), al.CONF)
                    self.assertEqual(w.read("conf-mode"), "0o600")
                    argv = w.read("pw-cat.argv").splitlines()
                    recs_argv = [a for a in argv if a.startswith("--record")]
                    self.assertEqual(len(recs_argv), 5, argv)
                    self.assertTrue(all("--target" not in a for a in recs_argv[:3]), argv)
                    self.assertTrue(all(f"--target {al.EC_SOURCE}" in a
                                        for a in recs_argv[3:]), argv)
                    plays = [a for a in argv if a.startswith("--playback")]
                    self.assertTrue(plays and all("--target" not in a for a in plays), argv)
                    # Well above the floor with the canceller: not floor-limited.
                    self.assertTrue(all(tones[hz][4] is None for hz in tones), lines)
                if verdict == "CANNOT_START":
                    self.assertTrue(any(l.startswith("step: ") for l in lines), lines)
                    self.assertEqual(tones[1000][1], "-")

    def test_verdict_rules(self):
        """The rules that decide the echo_cancel default, pinned on both sides."""
        floor = {1000: -120.0, 3000: -120.0}

        def v(red_1k, red_3k, without=-40.0, without_3k=None):
            w = {1000: without, 3000: without if without_3k is None else without_3k}
            return al.verdict(w, {1000: w[1000] - red_1k, 3000: w[3000] - red_3k}, floor)

        self.assertEqual(v(20, 18), "PASS")
        self.assertEqual(v(12, 20), "FAIL")  # the first tone fails
        self.assertEqual(v(20, 12), "FAIL")  # the last tone fails
        self.assertEqual(v(15.0, 15.0), "PASS")  # the boundary passes
        self.assertEqual(v(14.9, 15.0), "FAIL")
        self.assertEqual(v(15.0, 14.9), "FAIL")
        # NO_LEAK: every tone under 6 dB above the floor; 6.0 is a leak.
        self.assertEqual(v(0, 0, without=-115.0), "NO_LEAK")
        self.assertEqual(v(0, 0, without=-114.1), "NO_LEAK")
        self.assertEqual(v(0, 0, without=-114.0), "FAIL")
        self.assertEqual(v(0, 0, without=-113.0, without_3k=-115.0), "FAIL")  # one tone leaks
        self.assertEqual(v(0, 0, without=-115.0, without_3k=-113.0), "FAIL")
        self.assertNotEqual(v(20, 20, without=-115.0, without_3k=-40.0), "NO_LEAK")

    def test_floor_limited(self):
        # With the canceller the tone is gone to the floor: the line says so, the verdict stays.
        recs = leak_recs(-60.0, -58.0)[:3] + (silence(), silence())
        with World(recs=recs) as w:
            self.assertEqual(w.run(), 0, w.out.getvalue())
            tones = tone_lines(w.lines())
            self.assertEqual([tones[hz][4] for hz in (1000, 3000)],
                             [" floor_limited=1"] * 2, w.lines())
        recs = leak_recs(-60.0, -58.0)[:4] + (silence(),)
        with World(recs=recs) as w:
            w.run()
            tones = tone_lines(w.lines())
            self.assertEqual([tones[hz][4] for hz in (1000, 3000)], [None, " floor_limited=1"])

    def test_refuses_a_running_canceller(self):
        with World(recs=leak_recs(-60.0, -58.0), ec_listed=True) as w:
            self.assertEqual(w.run(), 4, w.out.getvalue())
            self.assertEqual(w.lines()[-2:], ["step: an echo canceller is already running",
                                              "REFUSED"])
            self.assertIsNone(w.read("pipewire.argv"), "started a second canceller")

    def test_a_program_that_cannot_start(self):
        for name, recs in (("pipewire", leak_recs(-60.0, -58.0)), ("pw-cat", ())):
            with self.subTest(name), World(recs=recs) as w:
                al.PROG[name] = str(w.dir / "missing" / name)
                self.assertEqual(w.run(), 3, w.out.getvalue())  # no exception escaped
                self.assertEqual(w.lines()[-2:], [f"step: {name} could not be started",
                                                  "CANNOT_START"])
                self.assertEqual([p for p in w.pids() if alive(p)], [])

    def test_signals_stop_cleanly(self):
        import signal
        import subprocess
        import time
        for sig in (signal.SIGTERM, signal.SIGINT):
            with self.subTest(sig=sig.name), World(recs=leak_recs(-60.0, -58.0)[:3]) as w:
                env = {"PATH": w.path(), "TMPDIR": str(w.dir), "HOME": str(w.dir)}
                tool = subprocess.Popen([PYTHON, str(HERE / "audio_leak.py"), "measure",
                                         "--settle", "0"], env=env, stdin=subprocess.DEVNULL,
                                        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                        text=True)
                try:
                    # Wait until it records through its own canceller (the 4th recording, which
                    # gets no data, so it waits there).
                    deadline = time.monotonic() + 20
                    while time.monotonic() < deadline:
                        argv = w.read("pw-cat.argv") or ""
                        if w.read("pipewire.argv") and argv.count("--record") >= 4:
                            break
                        time.sleep(0.05)
                    else:
                        self.fail(f"the tool never reached its canceller: {argv!r}")
                    time.sleep(0.2)
                    tool.send_signal(sig)
                    out, err = tool.communicate(timeout=15)
                finally:
                    if tool.poll() is None:
                        tool.kill()
                        tool.wait()
                self.assertEqual(tool.returncode, 128 + sig, err)
                lines = out.splitlines()
                self.assertTrue(lines[-1].startswith("stopped: "), lines)
                self.assertFalse(any(re.match(r"^(PASS|FAIL|CANNOT_START|NO_LEAK|REFUSED)$", l)
                                     for l in lines), lines)
                self.assertNotIn("Traceback", err)
                left = [p for p in w.pids() if alive(p)]
                self.assertEqual(left, [], "fakes left after the signal")

    def test_refuses_while_lantern_plays(self):
        for kw in ({"sink_inputs": 'Sink Input #12\n\tnode.name = "lantern-sound-3"\n'},
                   {"source_outputs": 'Source Output #9\n\tnode.name = "lantern-mic-3"\n'}):
            with self.subTest(**kw), World(recs=leak_recs(-60, -58), **kw) as w:
                self.assertEqual(w.run(), 4, w.out.getvalue())
                self.assertEqual(w.lines()[-1], "REFUSED")
                self.assertIsNone(w.read("pw-cat.argv"), "something was played or recorded")
                self.assertIsNone(w.read("played"))
                self.assertIsNone(w.read("pipewire.argv"))
        # Another program's stream does not refuse.
        with World(recs=leak_recs(-60, -58),
                   sink_inputs='Sink Input #3\n\tnode.name = "firefox"\n') as w:
            self.assertEqual(w.run(), 0, w.out.getvalue())

    def test_refuses_a_monitor_default(self):
        for default in ("alsa_output.pci-fake-device.analog-stereo.monitor\n", "", None):
            with self.subTest(default=default), World(recs=leak_recs(-60, -58),
                                                      default=default) as w:
                self.assertEqual(w.run(), 4, w.out.getvalue())
                self.assertEqual(w.lines()[-1], "REFUSED")
                self.assertIsNone(w.read("pw-cat.argv"))

    def test_prints_the_earphone_line_first(self):
        line = ("Take the earphones out of your ears (leave them plugged in). The test tone "
                "starts in 10 s.")
        with World(recs=leak_recs(-60, -58)) as w:
            self.assertEqual(w.run(), 0)
            self.assertEqual(w.lines()[0], line)
            # The wait came after the line and before anything was started or asked.
            self.assertEqual(w.waits, [(10, [], line + "\n")])
        with World(recs=leak_recs(-60, -58)) as w:
            self.assertEqual(w.run("--settle", "4"), 0)
            self.assertEqual(w.waits[0][0], 4)
            self.assertEqual(w.waits[0][1], [])
            self.assertTrue(w.lines()[0].endswith("The test tone starts in 4 s."))

    def test_kills_its_children(self):
        scenarios = (
            {"recs": leak_recs(-60, -58)},
            {"recs": leak_recs(-60, -58)[:3], "no_ec": True},
            {"recs": leak_recs(-60, -58), "sink_inputs": 'node.name = "lantern-sound-1"\n'},
            {"recs": ()},  # no recording comes out at all
            {"recs": leak_recs(-60, -58)[:3]},  # the canceller is up, its source gives nothing
        )
        for kw in scenarios:
            with self.subTest(n=len(kw.get("recs", ())), **{k: v for k, v in kw.items()
                                                            if k != "recs"}):
                with World(**kw) as w:
                    w.run()
                    left = [p for p in w.pids() if alive(p)]
                    self.assertEqual(left, [], w.out.getvalue())
        # An exception while the canceller runs (the first analysis through it raises).
        real, calls = al.tone_dbfs, []

        def failing(samples, hz):
            calls.append(hz)
            if len(calls) > 2 * len(al.TONES):
                raise RuntimeError("analysis failed")
            return real(samples, hz)

        with World(recs=leak_recs(-60, -58)) as w:
            al.tone_dbfs = failing
            try:
                with self.assertRaises(RuntimeError):
                    w.run()
            finally:
                al.tone_dbfs = real
            self.assertIsNotNone(w.read("pipewire.argv"), "the canceller never started")
            left = [p for p in w.pids() if alive(p)]
            self.assertEqual(left, [], w.out.getvalue())

    def test_prints_numbers_only(self):
        with World(recs=leak_recs(-60, -58)) as w:
            w.run()
            allowed = (re.compile(r"^Take the earphones .* starts in \d+ s\.$"), LINE,
                       re.compile(r"^(PASS|FAIL|CANNOT_START|NO_LEAK|REFUSED)$"),
                       re.compile(r"^(step|reason): [a-z' ,0-9.-]+$"))
            for line in w.lines():
                self.assertNotIn("fake-device", line)
                self.assertNotIn("alsa", line)
                self.assertTrue(any(r.match(line) for r in allowed), line)
        for kw in ({"no_ec": True, "recs": leak_recs(-60, -58)[:3]},
                   {"default": "alsa_output.pci-fake-device.monitor\n"}, {"recs": ()}):
            with World(**kw) as w:
                w.run()
                for line in w.lines():
                    self.assertNotIn("fake-device", line)
                    self.assertTrue(any(r.match(line) for r in allowed), line)


if __name__ == "__main__":
    unittest.main()
