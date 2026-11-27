#!/usr/bin/env python3
"""Measures how much of what this PC plays leaks into its default input (e.g. wired earphones
lying on the desk next to a headset microphone), without and with Lantern's echo canceller.

    python3 tools/audio_leak.py measure [--settle SECS]

It asks you to take the earphones out of your ears, waits, then for each test tone (1 kHz and
3 kHz at -20 dBFS, 3 s, the first second skipped) records the default input while playing the
tone on the default output, then again through its own echo canceller child (`pipewire -c`
with exactly lanternd's configuration, `host/lantern/src/audio/echo.rs`) recording the
canceller's source. A recording with nothing playing gives the noise floor.

Prints one line per tone, `tone=<hz> leak_without=<dB> leak_with=<dB> reduction=<dB>
floor=<dB>` (dBFS of the tone in the recording), then one verdict line:

    PASS          the canceller came up and cut every tone's leak by at least 15 dB   exit 0
    FAIL          less than 15 dB at some tone                                         exit 1
    CANNOT_START  the canceller's source never appeared (or a recording failed); the
                  `step:` line says which step                                         exit 3
    REFUSED       lanternd plays or records for a window now, or the default input is
                  a monitor or unreadable; nothing is played                           exit 4
    NO_LEAK       no tone leaks above the noise floor even without the canceller       exit 5

It prints numbers and verdicts only (no device names), reads no stdin, and kills every child
it started on any exit.
"""
import argparse
import array
import ctypes
import math
import os
import re
import select
import signal
import subprocess
import sys
import tempfile
import time

RATE = 48000
CHANNELS = 2
FRAME_BYTES = 4  # s16le stereo
TONES = (1000, 3000)
TONE_SECS = 3
SKIP_SECS = 1
LEVEL_DBFS = -20.0
SETTLE_SECS = 10
EC_SOURCE = "lantern.echo-cancel.source"
EC_READY = 3.0  # seconds for the canceller's source to appear
EC_POLL = 0.1
TOOL_LIMIT = 2.0  # one pactl call
RECORD_LIMIT = TONE_SECS + 3.0  # seconds one recording may take
PLAYER_LIMIT = 4.0  # seconds the tone may go on after its recording
PASS_DB = 15.0
NO_LEAK_DB = 6.0
EXIT = {"PASS": 0, "FAIL": 1, "CANNOT_START": 3, "REFUSED": 4, "NO_LEAK": 5}
EARPHONES = ("Take the earphones out of your ears (leave them plugged in). "
             "The test tone starts in {settle} s.")
LANTERN_NODE = re.compile(r'node\.name = "lantern-')
FLOOR_LIMITED_DB = 1.0  # leak_with this close to the floor: the floor, not the canceller, caps it
# The programs (by name on PATH; the self-tests point one at a missing path).
PROG = {"pw-cat": "pw-cat", "pipewire": "pipewire", "pactl": "pactl"}

# lanternd's echo canceller configuration, byte for byte (the self-test compares it with the
# text between the markers in host/lantern/src/audio/echo.rs).
CONF = """context.properties = { log.level = 2 }
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [
  { name = libpipewire-module-rt args = { } flags = [ ifexists nofail ] }
  { name = libpipewire-module-protocol-native }
  { name = libpipewire-module-client-node }
  { name = libpipewire-module-adapter }
  { name = libpipewire-module-echo-cancel
    args = {
      library.name = aec/libspa-aec-webrtc
      monitor.mode = true
      aec.args = { webrtc.gain_control = false }
      capture.props = { node.name = "lantern.echo-cancel.capture" node.passive = true }
      source.props = { node.name = "lantern.echo-cancel.source" node.description = "Lantern echo cancel" priority.session = 0 }
      sink.props = { node.name = "lantern.echo-cancel.reference" node.passive = true }
    }
  }
]
"""

sleep = time.sleep  # the self-tests replace it


def fmt_num(x):
    return f"{x:g}"


# ---- signal analysis -------------------------------------------------------------------------

def mono(raw):
    """s16le stereo bytes -> list of mono samples (the channels' mean)."""
    samples = array.array("h")
    samples.frombytes(raw[:len(raw) - len(raw) % FRAME_BYTES])
    if sys.byteorder != "little":
        samples.byteswap()
    return [(samples[i] + samples[i + 1]) / 2 for i in range(0, len(samples), 2)]


def tone_dbfs(samples, hz):
    """The level of the `hz` sine in `samples` (dBFS: a full-scale sine is 0), by Goertzel."""
    n = len(samples)
    if n == 0:
        return -200.0
    w = 2 * math.pi * hz / RATE
    coeff = 2 * math.cos(w)
    s1 = s2 = 0.0
    for x in samples:
        s1, s2 = x + coeff * s1 - s2, s1
    power = s1 * s1 + s2 * s2 - coeff * s1 * s2
    amplitude = 2 * math.sqrt(max(power, 0.0)) / n
    return 20 * math.log10(max(amplitude / 32768, 1e-10))


def tone_bytes(hz, secs):
    a = 10 ** (LEVEL_DBFS / 20) * 32767
    w = 2 * math.pi * hz / RATE
    out = array.array("h")
    for i in range(int(RATE * secs)):
        v = int(round(a * math.sin(w * i)))
        out.append(v)
        out.append(v)
    if sys.byteorder != "little":
        out.byteswap()
    return out.tobytes()


# ---- children --------------------------------------------------------------------------------

def _die_with_parent():
    try:
        ctypes.CDLL(None, use_errno=True).prctl(1, signal.SIGKILL)  # PR_SET_PDEATHSIG
    except OSError:
        pass


class StartFailed(Exception):
    """A program could not be started (the program's name only)."""


class Stopped(Exception):
    """SIGTERM or SIGINT arrived."""


class Children:
    """Every child this tool starts; all are killed on exit."""

    def __init__(self):
        self.procs = []

    def start(self, name, args, **kw):
        kw.setdefault("stdin", subprocess.DEVNULL)
        kw.setdefault("stdout", subprocess.DEVNULL)
        kw.setdefault("stderr", subprocess.DEVNULL)
        try:
            proc = subprocess.Popen([PROG[name], *args], preexec_fn=_die_with_parent, **kw)
        except (OSError, subprocess.SubprocessError):
            raise StartFailed(name) from None
        self.procs.append(proc)
        return proc

    @staticmethod
    def stop(proc):
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(1)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
        for f in (proc.stdout, proc.stdin):
            if f:
                f.close()

    def stop_all(self):
        for proc in self.procs:
            self.stop(proc)
        self.procs.clear()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.stop_all()
        return False


def pactl(*args):
    """pactl's stdout, or None when it fails or takes longer than TOOL_LIMIT."""
    try:
        r = subprocess.run([PROG["pactl"], *args], stdin=subprocess.DEVNULL, capture_output=True,
                           text=True, timeout=TOOL_LIMIT, preexec_fn=_die_with_parent)
    except (OSError, subprocess.SubprocessError):
        return None
    return r.stdout if r.returncode == 0 else None


def refusal():
    """Why not to measure now, or None."""
    for what in ("sink-inputs", "source-outputs"):
        text = pactl("list", what)
        if text is None:
            return "the PC's streams could not be listed"
        if LANTERN_NODE.search(text):
            return "lantern plays or records for a window now; close it and try again"
    source = (pactl("get-default-source") or "").strip()
    if not source:
        return "the default input could not be read"
    if source.endswith(".monitor"):
        return "the default input is a monitor of an output"
    return None


def has_ec_source():
    text = pactl("list", "short", "sources") or ""
    return any(len(l.split()) > 1 and l.split()[1] == EC_SOURCE for l in text.splitlines())


def _read(proc, want, deadline):
    buf = bytearray()
    fd = proc.stdout.fileno()
    while len(buf) < want:
        left = deadline - time.monotonic()
        if left <= 0:
            break
        ready, _, _ = select.select([fd], [], [], left)
        if not ready:
            break
        chunk = os.read(fd, 65536)
        if not chunk:
            break
        buf += chunk
    return bytes(buf[:want])


def record(kids, scratch, target=None, play_hz=None):
    """TONE_SECS of the default source (or `target`), the first SKIP_SECS dropped, while
    `play_hz` plays on the default output; None when the recording came out short."""
    fmt = ["--raw", "--format", "s16", "--rate", str(RATE), "--channels", str(CHANNELS)]
    rec_args = ["--record", *fmt]
    if target:
        rec_args += ["--target", target]
    recorder = kids.start("pw-cat", [*rec_args, "-"], stdout=subprocess.PIPE)
    player = None
    if play_hz:
        path = os.path.join(scratch, f"tone-{play_hz}.raw")
        if not os.path.exists(path):
            with open(path, "wb") as f:
                f.write(tone_bytes(play_hz, TONE_SECS + 1))
        with open(path, "rb") as tone:
            player = kids.start("pw-cat", ["--playback", *fmt, "-"], stdin=tone)
    want = TONE_SECS * RATE * FRAME_BYTES
    data = _read(recorder, want, time.monotonic() + RECORD_LIMIT)
    kids.stop(recorder)
    if player:
        # The tone is a second longer than the recording: let it end, then make sure.
        try:
            player.wait(PLAYER_LIMIT)
        except subprocess.TimeoutExpired:
            pass
        kids.stop(player)
    if len(data) < want:
        return None
    return mono(data[SKIP_SECS * RATE * FRAME_BYTES:])


def canceller(kids, scratch):
    """Starts the echo canceller child; returns it once its source is listed, else None."""
    path = os.path.join(scratch, "echo-cancel.conf")
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write(CONF)
    os.chmod(path, 0o600)
    proc = kids.start("pipewire", ["-c", path])
    deadline = time.monotonic() + EC_READY
    while True:
        if has_ec_source():
            return proc
        if time.monotonic() >= deadline or proc.poll() is not None:
            kids.stop(proc)
            return None
        time.sleep(EC_POLL)


# ---- the measurement -------------------------------------------------------------------------

def _tone_line(hz, without, with_, floor):
    def db(x):
        return "-" if x is None else f"{x:.1f}"
    reduction = None if with_ is None else without - with_
    line = (f"tone={hz} leak_without={db(without)} leak_with={db(with_)} "
            f"reduction={db(reduction)} floor={db(floor)}")
    if with_ is not None and abs(with_ - floor) <= FLOOR_LIMITED_DB:
        line += " floor_limited=1"  # the reduction may be capped by the floor, not the canceller
    return line


def verdict(without, with_, floor):
    """The verdict from per-tone levels (dicts by Hz): NO_LEAK when every tone's leak without
    the canceller is less than NO_LEAK_DB above the floor; else PASS when every tone's reduction
    is at least PASS_DB; else FAIL."""
    if all(without[hz] - floor[hz] < NO_LEAK_DB for hz in TONES):
        return "NO_LEAK"
    if all(without[hz] - with_[hz] >= PASS_DB for hz in TONES):
        return "PASS"
    return "FAIL"


def _verdict(verdict, why=None, label="step"):
    if why:
        print(f"{label}: {why}")
    print(verdict, flush=True)
    return EXIT[verdict]


def measure(settle):
    print(EARPHONES.format(settle=fmt_num(settle)), flush=True)
    sleep(settle)
    why = refusal()
    if why:
        return _verdict("REFUSED", why, "reason")
    with Children() as kids, tempfile.TemporaryDirectory(prefix="lantern-leak-") as scratch:
        try:
            return _measure(kids, scratch)
        except StartFailed as e:
            return _verdict("CANNOT_START", f"{e.args[0]} could not be started")


def _measure(kids, scratch):
    quiet = record(kids, scratch)
    if quiet is None:
        return _verdict("CANNOT_START", "recording the default input gave no sound data")
    floor = {hz: tone_dbfs(quiet, hz) for hz in TONES}
    without = {}
    for hz in TONES:
        rec = record(kids, scratch, play_hz=hz)
        if rec is None:
            return _verdict("CANNOT_START", "recording while the tone played gave no data")
        without[hz] = tone_dbfs(rec, hz)
    if has_ec_source():
        # Its source is not ours: lanternd's canceller, or one left over.
        return _verdict("REFUSED", "an echo canceller is already running")
    ec = canceller(kids, scratch)
    if ec is None:
        for hz in TONES:
            print(_tone_line(hz, without[hz], None, floor[hz]))
        return _verdict("CANNOT_START", "the echo canceller's source did not appear "
                                        f"within {fmt_num(EC_READY)} s")
    with_ = {}
    for hz in TONES:
        rec = record(kids, scratch, target=EC_SOURCE, play_hz=hz)
        if rec is None:
            return _verdict("CANNOT_START", "recording the echo canceller's source gave "
                                            "no data")
        with_[hz] = tone_dbfs(rec, hz)
    kids.stop(ec)
    for hz in TONES:
        print(_tone_line(hz, without[hz], with_[hz], floor[hz]))
    return _verdict(verdict(without, with_, floor))


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Measures how much of what this PC plays leaks into its default input, "
                    "without and with Lantern's echo canceller.")
    sub = parser.add_subparsers(dest="cmd", required=True)
    m = sub.add_parser("measure", help="measure the leak without and with the echo canceller")
    m.add_argument("--settle", type=float, default=SETTLE_SECS, metavar="SECS",
                   help=f"seconds to wait before the tone (default {SETTLE_SECS})")
    args = parser.parse_args(argv)

    def on_signal(signum, frame):
        raise Stopped(signum)

    old = {s: signal.signal(s, on_signal) for s in (signal.SIGTERM, signal.SIGINT)}
    try:
        return measure(args.settle)
    except Stopped as e:
        # Every child was stopped on the way out (Children's exit); no verdict.
        print("stopped: a signal ended the measurement; nothing was decided", flush=True)
        return 128 + e.args[0]
    finally:
        for s, h in old.items():
            signal.signal(s, h)


if __name__ == "__main__":
    sys.exit(main())
