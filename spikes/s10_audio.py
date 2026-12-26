"""S10: can the shell uid move one app's sound and microphone onto Lantern's link (no Bluetooth, no root)?

A throwaway app (dev.lantern.probe.audio, its own uid) plays a tone and listens for a tone. A shell-uid
app_process registers two audio rules for that uid only: what it plays comes to us instead of an output
(players mix, LOOP_BACK), what it records comes from us instead of a microphone (injector mix, LOOP_BACK).

  python3 spikes/s10_audio.py <serial> baseline   settings, audio facts, /data/local/tmp, probe packages
  python3 spikes/s10_audio.py <serial> main       install, tests A-G, uninstall (also on failure)
  python3 spikes/s10_audio.py <serial> bridge-dry real samples both ways over adb, file to file, through the probe's echo
  python3 spikes/s10_audio.py <serial> bridge <pkg> <user> [secs]
                                                  part 2, with Sahaj: the PC's microphone and speakers for one real
                                                  app, by its package and Android user (never written into this file)
  python3 spikes/s10_audio.py <serial> reccb      does the shell uid see the app start and stop recording?
  python3 spikes/s10_audio.py <serial> nolooper   rules registered as the helper runs (its main looper never loops)
  python3 spikes/s10_audio.py <serial> limit      how many rule pairs the phone takes (uids nobody uses)
  python3 spikes/s10_audio.py <serial> uid <pkg> <user>
                                                  which reads give a package's uid in another Android user
  python3 spikes/s10_audio.py <serial> cleanup    uninstall the probe, remove the spike's files
  python3 spikes/s10_audio.py <serial> check      before/after table against the baseline

Phone rules: every step first reads the phone's audio mode and refuses unless it is MODE_NORMAL (changing
rules can click in a running call). The probe never sets the audio mode. No real app is started, stopped or
matched. Tests F1/F2 run a few seconds without a rule: F1 reads the phone's current microphone (numbers
only, nothing stored), F2 plays a very quiet tone on the phone's current output.
Privacy: raw dumpsys output stays in the git-ignored spikes/raw/. Printed output is counts and numbers.
"""
import json
import queue
import re
import subprocess
import sys
import threading
import time
from pathlib import Path
import common
from common import ROOT, ADB

PKG = 'dev.lantern.probe.audio'
SVC = PKG + '/.ToneService'
SPIKE_FILES = ('lantern-probe.jar', 'lantern-probe-scrcpy.jar')
KEYS = (('secure', 'default_input_method'), ('secure', 'enabled_input_methods'),
        ('secure', 'accessibility_enabled'), ('global', 'stay_on_while_plugged_in'),
        ('global', 'mode_ringer'), ('system', 'volume_music_speaker'), ('system', 'volume_voice_earpiece'))
REMOTE_SUBMIX = 25  # AudioDeviceInfo.TYPE_REMOTE_SUBMIX


def adb(*a, check=True, timeout=60):
    return common.adb(*a, check=check, timeout=timeout)


def sh(cmd, check=False, timeout=60):
    return adb('shell', cmd, check=check, timeout=timeout)


def run_dir():
    cur = ROOT / 'raw' / f's10_current_{common.SERIAL}'
    if cur.exists():
        return Path(cur.read_text().strip())
    d = ROOT / 'raw' / f's10_{common.SERIAL}_{time.time_ns()}'
    d.mkdir(parents=True, mode=0o700)
    cur.write_text(str(d))
    return d


def record(phase, data):
    f = run_dir() / 'result.json'
    allr = json.loads(f.read_text()) if f.exists() else {}
    allr[phase] = data
    f.write_text(json.dumps(allr, indent=2))
    print(json.dumps({phase: data}, indent=2), flush=True)


def audio_facts(name=None):
    d = sh('dumpsys audio', timeout=30)
    if name:
        (run_dir() / name).write_text(d)
    mode = re.search(r'Actual mode = (\w+)', d)
    return {
        'mode': mode.group(1) if mode else None,
        'policies': len(re.findall(r'^\d+ AudioMix, reg:', d, re.M)),
        'mixes': sum(int(n) for n in re.findall(r'^(\d+) AudioMix, reg:', d, re.M)),
        'route_clients': d.count('[CommunicationRouteClient:'),
        'sco_on': bool(re.search(r'Bluetooth SCO on, requested: true, applied: true', d)),
        'a2dp_suspended': bool(re.search(r'Bluetooth A2DP suspended.*applied true', d)),
    }


def state():
    return {
        'settings': {f'{ns} {k}': sh(f'settings get {ns} {k}').strip() for ns, k in KEYS},
        'audio': audio_facts(),
        'tmp': sorted(sh('ls /data/local/tmp').split()),
        'probe_packages': sh('pm list packages --user 0 2>/dev/null | grep -c lantern.probe').strip(),
        'scopin_running': sh("pgrep -f '[S]coPin pin' | wc -l").strip(),
    }


def require_idle(what):
    a = audio_facts()
    if a['mode'] != 'MODE_NORMAL':
        raise SystemExit(f'REFUSED before {what}: phone audio mode is {a["mode"]} (in a call)')


class Probe:
    """The shell-uid rule holder. Lines are kept with the time they arrived."""
    def __init__(self, uid):
        self.p = common.shell_probe('audio', f'uid={uid}')
        self.lines = []
        self.q = queue.Queue()
        threading.Thread(target=self._read, daemon=True).start()
        line = self.until(lambda l: l.startswith('OK ready'), 20)
        self.pid = int(re.search(r'pid=(\d+)', line).group(1))

    def _read(self):
        for line in self.p.stdout:
            self.lines.append((time.monotonic(), line.rstrip()))
            self.q.put(line.rstrip())
        self.q.put(None)

    def until(self, pred, timeout=10):
        end = time.monotonic() + timeout
        while True:
            left = end - time.monotonic()
            if left <= 0:
                raise TimeoutError('shell probe silent: ' + repr([l for _, l in self.lines[-6:]]))
            try:
                line = self.q.get(timeout=left)
            except queue.Empty:
                continue
            if line is None:
                raise RuntimeError('shell probe exited: ' + repr([l for _, l in self.lines[-12:]]))
            if pred(line):
                return line
            if line.startswith('ERR command='):
                raise RuntimeError(line)

    def cmd(self, line):
        if line.startswith('reg'):
            require_idle(line)
        self.p.stdin.write(line + '\n')
        self.p.stdin.flush()
        return self.until(lambda l: l == 'OK command=' + line)

    def since(self, t0, prefix):
        return [l for t, l in self.lines if t >= t0 and l.startswith(prefix)]

    def close(self):
        if self.p.poll() is None:
            try:
                self.p.stdin.write('quit\n')
                self.p.stdin.flush()
                self.p.wait(timeout=8)
            except Exception:
                self.p.kill()


class Events:
    """The probe app's logcat events (numbers only), kept with arrival time."""
    def __init__(self):
        self.items = []
        self.p = subprocess.Popen([ADB, '-s', common.SERIAL, 'logcat', '-v', 'raw', '-T', '1', 'LanternProbe:I', '*:S'],
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.p.stdout:
            e = common.parse_event(line)
            if e and e.get('app') == 'audio':
                self.items.append((time.monotonic(), e))

    def tag(self, tag, name=None):
        return [e for _, e in self.items if e.get('tag') == tag and (name is None or e.get('event') == name)]

    def close(self):
        self.p.terminate()


def start(tag, secs, play_hz=0, usage=2, rec_src=-1, find_hz=440, amp=1600):
    require_idle('test ' + tag)
    out = sh(f'am start-foreground-service --user 0 -n {SVC} --es tag {tag} --ei secs {secs} --ei play_hz {play_hz} '
             f'--ei usage {usage} --ei rec_src {rec_src} --ei find_hz {find_hz} --ei amp {amp}')
    if 'Error' in out or 'Exception' in out:
        raise RuntimeError(f'start {tag}: {out.strip()[:300]}')


def cap(lines):
    """[(rms, share1000)] from the shell probe's CAP lines."""
    return [(int(re.search(r'rms=(\d+)', l).group(1)), float(re.search(r'share1000=([\d.]+)', l).group(1))) for l in lines]


def rec_rows(ev, tag):
    return [(e['sec'], e['rms'], e['share'], e.get('dev'), e.get('cfg_dev'), e.get('silenced')) for e in ev.tag(tag, 'rec')]


def play_rows(ev, tag):
    return [(e['sec'], e.get('dev')) for e in ev.tag(tag, 'play')]


def errors(ev, tag):
    return [f"{e.get('where')}: {e.get('error', e.get('code'))}" for e in ev.tag(tag, 'error')]


def baseline():
    common.require_device()
    f = run_dir() / 'baseline.json'
    if f.exists():
        raise SystemExit('baseline exists; remove spikes/raw/s10_current_<serial> for a new run')
    s = state()
    audio_facts('audio-baseline.txt')
    f.write_text(json.dumps(s, indent=2))
    record('baseline', {'audio': s['audio'], 'tmp_count': len(s['tmp']), 'probe_packages': s['probe_packages'],
                        'scopin_running': s['scopin_running']})


def cleanup():
    sh(f'am force-stop {PKG}')
    out = adb('uninstall', '--user', '0', PKG, check=False).strip()
    for f in SPIKE_FILES:
        sh(f'rm -f /data/local/tmp/{f}')
    left = sh("pgrep -f '[d]ev.lantern.probeshell.Main audio' | wc -l").strip()
    record('cleanup', {'uninstall': out, 'shell_probe_left': left})


def main():
    common.require_device()
    if not (run_dir() / 'baseline.json').exists():
        raise SystemExit('run baseline first')
    require_idle('install')
    res = {}
    adb('install', '--user', '0', str(ROOT / 'out/probe-audio.apk'), timeout=120)
    ev = probe = None
    try:
        sh(f'pm grant --user 0 {PKG} android.permission.RECORD_AUDIO', check=True)
        uid = int(re.search(r'uid:(\d+)', sh(f'pm list packages --user 0 -U {PKG}')).group(1))
        res['probe_uid_is_app'] = 10000 <= uid < 20000
        ev = Events()
        time.sleep(1)
        probe = Probe(uid)
        st = probe.until(lambda l: l.startswith('STATUS'), 10)
        res['start_status'] = st
        if 'mode=0' not in st:
            raise SystemExit('REFUSED: ' + st)

        # A: voice-call sound, rule first.
        t = time.monotonic(); probe.cmd('reg play'); res['reg_play'] = probe.since(t, 'REG')
        t = time.monotonic(); start('A', 6, play_hz=1000, usage=2); time.sleep(9)
        res['A_voice_playback'] = {'cap': cap(probe.since(t, 'CAP')), 'app_out_dev': play_rows(ev, 'A'), 'errors': errors(ev, 'A')}
        # B: media sound, same rule.
        t = time.monotonic(); start('B', 6, play_hz=1000, usage=1); time.sleep(9)
        res['B_media_playback'] = {'cap': cap(probe.since(t, 'CAP')), 'app_out_dev': play_rows(ev, 'B'), 'errors': errors(ev, 'B')}
        # C: voice-call microphone, rule first.
        t = time.monotonic(); probe.cmd('reg mic'); res['reg_mic'] = probe.since(t, 'REG')
        start('C', 6, rec_src=7); time.sleep(9)
        res['C_voice_mic'] = {'rec': rec_rows(ev, 'C'), 'errors': errors(ev, 'C')}
        # D: plain microphone source.
        start('D', 6, rec_src=1); time.sleep(9)
        res['D_plain_mic'] = {'rec': rec_rows(ev, 'D'), 'errors': errors(ev, 'D')}
        # E: both at once, like a call.
        t = time.monotonic(); start('E', 6, play_hz=1000, usage=2, rec_src=7); time.sleep(9)
        res['E_both'] = {'cap': cap(probe.since(t, 'CAP')), 'rec': rec_rows(ev, 'E'), 'app_out_dev': play_rows(ev, 'E'), 'errors': errors(ev, 'E')}
        probe.cmd('unreg mic'); probe.cmd('unreg play')
        res['after_unreg'] = audio_facts()

        # F1: the app is already recording when the rule arrives, and still recording when it goes.
        start('F1', 14, rec_src=7); time.sleep(5)
        probe.cmd('reg mic'); time.sleep(5)
        probe.cmd('unreg mic'); time.sleep(6)
        res['F1_mic_midstream'] = {'rec': rec_rows(ev, 'F1'), 'errors': errors(ev, 'F1'), 'rule_on_at_sec': 5, 'rule_off_at_sec': 10}
        # F2: the app is already playing (very quietly) when the rule arrives.
        t = time.monotonic(); start('F2', 14, play_hz=1000, usage=2, amp=200); time.sleep(5)
        probe.cmd('reg play'); time.sleep(5)
        probe.cmd('unreg play'); time.sleep(6)
        res['F2_play_midstream'] = {'cap': cap(probe.since(t, 'CAP')), 'app_out_dev': play_rows(ev, 'F2'), 'errors': errors(ev, 'F2'),
                                    'rule_on_at_sec': 5, 'rule_off_at_sec': 10}

        # G: the rule holder is killed while the app plays and records.
        probe.cmd('reg play'); probe.cmd('reg mic')
        res['G_before_kill'] = audio_facts()
        start('G', 12, play_hz=1000, usage=2, rec_src=7, amp=200); time.sleep(5)
        sh(f'kill -9 {probe.pid}'); t_kill = time.monotonic()
        gone = None
        while time.monotonic() - t_kill < 6:
            a = audio_facts()
            if a['mixes'] == res['after_unreg']['mixes']:
                gone = round(time.monotonic() - t_kill, 1); break
        time.sleep(8)
        res['G_kill'] = {'rules_gone_after_s': gone, 'rec': rec_rows(ev, 'G'), 'app_out_dev': play_rows(ev, 'G'),
                         'errors': errors(ev, 'G'), 'after': audio_facts()}
    finally:
        if probe:
            probe.close()
        if ev:
            ev.close()
        record('main', res)
        cleanup()


BRIDGE = ('CLASSPATH=/data/local/tmp/lantern-probe.jar:/data/local/tmp/lantern-probe-scrcpy.jar '
          'app_process / dev.lantern.probeshell.Main audio-bridge uid={uid} leg={leg}')
PCM = ['--raw', '--format', 's16', '--rate', '48000', '--channels', '2']


def push_jars():
    common.shell_probe('ping').wait(timeout=30)


def leg(uid, name, **kw):
    """One bridge leg: `adb shell -T` keeps stdout binary and stderr apart."""
    return subprocess.Popen([ADB, '-s', common.SERIAL, 'shell', '-T', BRIDGE.format(uid=uid, leg=name)], **kw)


def stop_legs(*procs):
    for p in procs:
        if p and p.poll() is None:
            p.terminate()
            try:
                p.wait(timeout=5)
            except subprocess.TimeoutExpired:
                p.kill()
    time.sleep(1)
    # A leg that outlived its adb client still holds its rule: end it by pid (the pattern cannot match this shell).
    sh("for p in $(pgrep -f '[d]ev.lantern.probeshell.Main audio-bridge'); do kill $p; done")
    time.sleep(1)
    return sh("pgrep -f '[d]ev.lantern.probeshell.Main audio-bridge' | wc -l").strip()


def share_per_second(path, hz):
    import numpy as np
    a = np.fromfile(path, dtype='<i2')[::2].astype(float)
    out = []
    for i in range(0, len(a) - 48000 + 1, 48000):
        x = a[i:i + 48000]
        e = float((x * x).sum())
        g = abs(np.exp(-2j * np.pi * hz * np.arange(48000) / 48000) @ x) ** 2
        out.append((int((e / 48000) ** .5), round(2 * g / (48000 * e), 3) if e else 0.0))
    return out


def bridge_dry():
    import numpy as np
    common.require_device()
    require_idle('bridge-dry')
    d = Path(f'/run/user/{__import__("os").getuid()}') / f's10-{time.time_ns()}'
    d.mkdir(mode=0o700)
    res = {}
    mic = play = ev = None
    adb('install', '--user', '0', str(ROOT / 'out/probe-audio.apk'), timeout=120)
    try:
        sh(f'pm grant --user 0 {PKG} android.permission.RECORD_AUDIO', check=True)
        uid = int(re.search(r'uid:(\d+)', sh(f'pm list packages --user 0 -U {PKG}')).group(1))
        push_jars()
        n = np.arange(48000 * 25)
        tone = (np.sin(2 * np.pi * 440 * n / 48000) * 8000).astype('<i2')
        np.repeat(tone, 2).tofile(d / 'in.raw')
        ev = Events()
        play = leg(uid, 'play', stdout=open(d / 'out.raw', 'wb'), stderr=subprocess.PIPE)
        mic = leg(uid, 'mic', stdin=open(d / 'in.raw', 'rb'), stderr=subprocess.PIPE)
        time.sleep(3)
        res['rules'] = audio_facts()
        require_idle('echo')
        sh(f'am start-foreground-service --user 0 -n {SVC} --es tag X --ei secs 10 --ei rec_src 7 --ei usage 2 --ei echo 1')
        time.sleep(13)
        res['left_running'] = stop_legs(mic, play)
        res['echo_devs'] = sorted({(e.get('in_dev'), e.get('out_dev')) for e in ev.tag('X', 'echo')})
        res['errors'] = errors(ev, 'X')
        res['out_seconds'] = share_per_second(d / 'out.raw', 440)
        res['after'] = audio_facts()
    finally:
        stop_legs(mic, play)
        if ev:
            ev.close()
        for f in d.iterdir():
            f.unlink()
        d.rmdir()
        record('bridge_dry', res)
        cleanup()


def routes():
    """(input device names in use, device names of outputs that are playing), from dumpsys media.audio_policy."""
    d = sh('dumpsys media.audio_policy', timeout=30)
    ins = d[d.find('\n Inputs ('):d.find('Total Effects CPU')]
    outs = d[d.find('\n Outputs ('):d.find('\n Inputs (')]
    active = []
    for block in re.split(r'\n  \d+\. Port ID', outs)[1:]:
        if re.search(r'Global active count: [1-9]', block):
            active += re.findall(r'AUDIO_DEVICE_OUT_\w+', block.split('Global active count')[0])
    return tuple(sorted(set(re.findall(r'AUDIO_DEVICE_IN_\w+', ins)))), tuple(sorted(set(active)))


def bridge(pkg, user, secs):
    """Part 2: the app's sound on the PC's default output, the PC's default microphone as the app's microphone."""
    common.require_device()
    require_idle('bridge')
    # The shell may not list a work profile's packages (SecurityException on the Motorola): the app id is
    # in the package dump, and the uid is user * 100000 + app id.
    m = re.search(r'\b(?:appId|userId)=(\d+)', sh(f'dumpsys package {pkg}', timeout=30))
    if not m:
        raise SystemExit('package not found')
    uid = user * 100000 + int(m.group(1))
    push_jars()
    res = {'uid_user': uid // 100000}
    props = '{ media.name="Lantern spike: phone app sound" application.name="Lantern spike" }'
    play = leg(uid, 'play', stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    out = subprocess.Popen(['pw-cat', '--playback', *PCM, '--latency', '40ms', '-P', props, '-'], stdin=play.stdout)
    rec = subprocess.Popen(['pw-cat', '--record', *PCM, '--latency', '20ms', '-P',
                            '{ media.name="Lantern spike: PC microphone" application.name="Lantern spike" }', '-'], stdout=subprocess.PIPE)
    mic = leg(uid, 'mic', stdin=rec.stdout, stderr=subprocess.DEVNULL)
    try:
        time.sleep(3)
        res['rules'] = audio_facts()
        print(json.dumps({'bridge_up': res}), flush=True)
        end = time.monotonic() + secs
        seen, last, call_seen, normal_since = [], None, False, None
        while time.monotonic() < end and play.poll() is None and mic.poll() is None:
            time.sleep(2)
            a = audio_facts()
            cur = (a['mode'], *routes())
            if cur != last:
                last = cur
                row = {'t': round(secs - (end - time.monotonic())), 'mode': cur[0], 'inputs': cur[1], 'active_outputs': cur[2]}
                seen.append(row)
                print(json.dumps(row), flush=True)
            # Done 20 s after a call ended.
            if a['mode'] != 'MODE_NORMAL':
                call_seen, normal_since = True, None
            elif call_seen:
                normal_since = normal_since or time.monotonic()
                if time.monotonic() - normal_since > 20:
                    break
        res['seen'] = seen
        res['call_seen'] = call_seen
        res['legs_alive_at_end'] = [play.poll() is None, mic.poll() is None]
    finally:
        for p in (out, rec):
            p.terminate()
        res['left_running'] = stop_legs(mic, play)
        res['after'] = audio_facts()
        record('bridge', res)
        for f in SPIKE_FILES:
            sh(f'rm -f /data/local/tmp/{f}')


def reccb():
    """Does the shell uid see the moment the app starts and stops recording (so the PC microphone is opened only then)?"""
    common.require_device()
    require_idle('reccb')
    res = {}
    probe = None
    adb('install', '--user', '0', str(ROOT / 'out/probe-audio.apk'), timeout=120)
    try:
        sh(f'pm grant --user 0 {PKG} android.permission.RECORD_AUDIO', check=True)
        uid = int(re.search(r'uid:(\d+)', sh(f'pm list packages --user 0 -U {PKG}')).group(1))
        probe = Probe(uid)
        probe.cmd('reg mic')  # the app then records our tone, not a real microphone
        t = time.monotonic()
        start('R', 4, rec_src=7)
        time.sleep(8)
        res['callbacks'] = [(round(ts - t, 1), l) for ts, l in probe.lines if ts >= t and l.startswith('RECCB')]
    finally:
        if probe:
            probe.close()
        record('reccb', res)
        cleanup()


def one_shot(*args):
    """Runs one probe-shell command to its end and removes the spike's jars again."""
    common.require_device()
    require_idle(args[0])
    p = common.shell_probe(*args)
    out, _ = p.communicate(timeout=120)
    for f in SPIKE_FILES:
        sh(f'rm -f /data/local/tmp/{f}')
    return [l for l in out.splitlines() if l.startswith(('LIMIT', 'UID', 'ERR', 'REG', 'NOLOOPER'))]


def limit():
    record('limit', one_shot('audio-limit', 'pairs=12'))


def nolooper():
    """As the helper runs: the main looper never loops; rules for a uid nobody uses, callbacks on their own looper.

    Run it twice 1 s apart (two shells) for the two-holders row."""
    record('nolooper', one_shot('audio-nolooper', 'mode=set'))


def uid_reads(pkg, user):
    # Printed, not recorded: the result names nothing, but the command line holds a package name.
    print('\n'.join(one_shot('uid', f'pkg={pkg}', f'user={user}')))


def check():
    before = json.loads((run_dir() / 'baseline.json').read_text())
    after = state()
    audio_facts('audio-after.txt')
    record('check', {'changes': common.diff(before, after), 'audio_after': after['audio'],
                     'scopin_running': after['scopin_running'], 'probe_packages': after['probe_packages']})


if __name__ == '__main__':
    common.SERIAL = sys.argv[1]
    if sys.argv[2] == 'uid':
        uid_reads(sys.argv[3], int(sys.argv[4]))
    elif sys.argv[2] == 'bridge':
        bridge(sys.argv[3], int(sys.argv[4]), int(sys.argv[5]) if len(sys.argv) > 5 else 600)
    else:
        {'baseline': baseline, 'main': main, 'bridge-dry': bridge_dry, 'reccb': reccb, 'limit': limit, 'nolooper': nolooper, 'cleanup': cleanup, 'check': check}[sys.argv[2]]()
