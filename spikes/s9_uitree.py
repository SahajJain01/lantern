"""S9: element tree of a Lantern-style virtual display through a shell-uid UiAutomation.

Phases (run in this order; each appends to spikes/raw/s9_<run>/result.json):
  baseline   record the settings table, /data/local/tmp, displays, app_process list, lantern status
  main       Q1, Q2, Q4, Q5, Q6, Q8 on a Lantern-style display with Settings (+ the probe's EditText)
  clash      Q3: `uiautomator events`/`dump` against ours, both directions; Q4 kill -9 release
  sync       Q7: sync-frame request on the probe encoder, NAL types of the key frame
  cleanup    uninstall the probe, remove the spike's files, stop strays
  check      before/after table and cleanup evidence

Privacy: the tree JSON (Settings' top page, the probe's activity) and raw logcat stay in the git-ignored
spikes/raw/. Printed output carries counts, timings, flags and class names only. `uiautomator`'s own
dumps are written on the phone, never pulled, and deleted.
"""
import json
import re
import shlex
import subprocess
import sys
import threading
import queue
import time
from pathlib import Path
import common
from common import ROOT, ADB, shell_probe
from session import Session

SERIAL = common.SERIAL  # 20e9318 only; never another phone
assert SERIAL == '20e9318'
PROBE = 'dev.lantern.probe'
SETTINGS = 'com.android.settings'
LANTERN_FLAGS = ('PUBLIC,PRESENTATION,OWN_CONTENT_ONLY,SUPPORTS_TOUCH,ROTATES_WITH_CONTENT,'
                 'DESTROY_CONTENT_ON_REMOVAL,TRUSTED,OWN_DISPLAY_GROUP,ALWAYS_UNLOCKED,'
                 'TOUCH_FEEDBACK_DISABLED,OWN_FOCUS')
# Portrait, phone-like density: Settings stays single-pane (no second pane showing a sub-page).
SIZE, DPI = '720x1440', '320'
KEYS = (('secure', 'enabled_accessibility_services'), ('secure', 'accessibility_enabled'),
        ('secure', 'default_input_method'), ('secure', 'enabled_input_methods'),
        ('global', 'stay_on_while_plugged_in'), ('global', 'window_animation_scale'),
        ('global', 'transition_animation_scale'), ('global', 'animator_duration_scale'))
SPIKE_FILES = ('lantern-probe.jar', 'lantern-probe-scrcpy.jar', 's9-dump.xml', 's9-dump2.xml')
# Settings top-page entries used for the tap/click checks (system labels, harmless sub-pages).
TARGETS = ('Display', 'Sound & vibration', 'Storage', 'Battery')


def sh(*a, **kw):
    return common.shell(*a, **kw)


def run_dir():
    cur = ROOT / 'raw' / 's9_current'
    if cur.exists():
        return Path(cur.read_text().strip())
    d = ROOT / 'raw' / f's9_{time.time_ns()}'
    d.mkdir(parents=True, mode=0o700)
    cur.write_text(str(d))
    return d


def record(phase, data):
    f = run_dir() / 'result.json'
    allr = json.loads(f.read_text()) if f.exists() else {}
    allr[phase] = data
    f.write_text(json.dumps(allr, indent=2, ensure_ascii=False))
    print(json.dumps({phase: data}, indent=2, ensure_ascii=False), flush=True)


def raw(name, text):
    (run_dir() / name).write_text(text)


def table():
    return {f'{ns} {k}': sh('settings', 'get', ns, k).strip() for ns, k in KEYS}


def tmp_list():
    return sorted(l.split()[-1] for l in sh('ls', '-la', '/data/local/tmp').splitlines()[1:]
                  if l.split() and l.split()[-1] not in ('.', '..'))


def display_counts():
    d = sh('dumpsys', 'display')
    return {'LanternProbe': d.count('LanternProbe'), 'mDisplayId': len(re.findall(r'mDisplayId=', d))}


def app_processes():
    return [l.strip() for l in adb_shell("ps -A -o pid,args | grep app_process | grep -v grep").splitlines()]


def adb_shell(cmd, check=False, timeout=60):
    return common.adb('shell', cmd, check=check, timeout=timeout)


def lantern_status():
    p = subprocess.run(['lantern', 'status'], capture_output=True, text=True, timeout=20)
    try:
        s = json.loads(p.stdout)
    except json.JSONDecodeError:
        return p.stdout.strip()
    # Only the spike phone's row and the window list matter here.
    return {'state': s.get('state'), 'windows': s.get('windows'),
            'xiaomi': [x for x in s.get('phones', []) if x.get('serial') == SERIAL]}


def mark(tag):
    """A logcat line to cut the log at, and the phone's epoch for it."""
    adb_shell(f'log -t S9 {shlex.quote(tag)}')
    return float(adb_shell('date +%s.%N').strip())


def logcat_since(t0, name):
    out = common.adb('logcat', '-d', '-v', 'epoch', '-b', 'main,system,events,crash', timeout=60)
    keep = []
    for line in out.splitlines():
        m = re.match(r'\s*(\d+\.\d+)\s', line)
        if m and float(m.group(1)) >= t0:
            keep.append(line)
    raw(name, '\n'.join(keep))
    return keep


def interesting(lines):
    """Lines about UiAutomation/accessibility/our probe/the helper; tag and message head only."""
    pat = re.compile(r'UiAutomation|AccessibilityManager|A11y|ccessibility|uiautomator|S9|lantern\b|'
                     r'probeshell|registerUiTest|already registered', re.I)
    out = []
    for l in lines:
        if pat.search(l):
            out.append(l[:220])
    return out


class Ui:
    """A second shell-uid app_process holding (or failing to hold) the UiAutomation."""
    def __init__(self):
        self.p = shell_probe('ui')
        self.q = queue.Queue()
        self.trees = []
        self.lines = []
        def rd():
            for line in self.p.stdout:
                line = line.rstrip('\n')
                if line.startswith('TREE '):
                    self.trees.append(json.loads(line[5:]))
                    self.q.put('TREE')
                else:
                    self.lines.append(line)
                    self.q.put(line)
            self.q.put(None)
        threading.Thread(target=rd, daemon=True).start()
        line = self.until(lambda l: l.startswith('OK ui_ready'), 20)
        self.pid = int(line.split('pid=')[1])

    def until(self, pred, timeout=20):
        end = time.monotonic() + timeout
        while True:
            left = end - time.monotonic()
            if left <= 0:
                raise TimeoutError('ui stalled: ' + repr(self.lines[-6:]))
            try:
                line = self.q.get(timeout=left)
            except queue.Empty:
                raise TimeoutError('ui stalled: ' + repr(self.lines[-6:]))
            if line is None:
                raise RuntimeError('ui exited: ' + '\n'.join(self.lines[-20:]))
            if pred(line):
                return line

    def cmd(self, line, timeout=30):
        """Send a command; return its event lines (everything up to OK/ERR command=line)."""
        start = len(self.lines)
        t0 = time.monotonic()
        self.p.stdin.write(line + '\n')
        self.p.stdin.flush()
        end = self.until(lambda l: l in ('OK command=' + line,) or l.startswith('ERR command=' + line + ' '), timeout)
        host_ms = round((time.monotonic() - t0) * 1000)
        evs = [common.parse_event(l) for l in self.lines[start:] if l.startswith('event=')]
        return {'ok': end.startswith('OK'), 'err': None if end.startswith('OK') else end, 'host_ms': host_ms,
                'events': evs}

    def close(self):
        if self.p.poll() is None:
            try:
                self.p.stdin.write('quit\n')
                self.p.stdin.flush()
                self.p.stdin.close()
            except BrokenPipeError:
                pass
            try:
                self.p.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.p.kill()


def ev(r, name):
    for e in r['events']:
        if e and e.get('event') == name:
            return e
    return None


def nodes(tree):
    out = []
    def walk(n, parent):
        out.append((n, parent))
        for c in n.get('ch', []):
            walk(c, n)
    for w in tree['windows']:
        if w['root']:
            walk(w['root'], None)
    return out


def find_target(tree):
    """(label, clickable node) for the first TARGETS label on the page; label is a system string."""
    ns = nodes(tree)
    parents = {}
    for n, p in ns:
        parents[n['id']] = p
    for label in TARGETS:
        for n, p in ns:
            if n.get('text') == label:
                cur = n
                while cur is not None and 'c' not in cur['f']:
                    cur = parents.get(cur['id'])
                if cur is not None:
                    return label, cur
    return None, None


def top_activity(display):
    """Resumed activity component on `display` (component name only)."""
    out = adb_shell('dumpsys activity activities')
    cur = None
    for line in out.splitlines():
        m = re.search(r'Display #(\d+)', line)
        if m:
            cur = int(m.group(1))
        if cur == display and 'topResumedActivity=' in line:
            m = re.search(r'\{\S+ \S+ (\S+)', line)
            return m.group(1) if m else line.strip()[:120]
    return None


def title_has(tree, label):
    return any(n.get('text') == label for n, _ in nodes(tree))


def baseline():
    common.require_device()
    data = {'settings': table(), 'tmp': tmp_list(), 'displays': display_counts(),
            'app_process': app_processes(), 'lantern_status': lantern_status(),
            'wakefulness': adb_shell("dumpsys power | grep -m1 mWakefulness=").strip(),
            'deviceLocked': adb_shell("dumpsys trust | grep -o 'deviceLocked=[0-9]'").strip(),
            'probe_installed': PROBE in adb_shell(f'pm list packages {PROBE}'),
            'uiautomator_running': adb_shell("pidof uiautomator").strip()}
    f = ROOT / 'raw' / 's9_baseline.json'
    if not f.exists():
        common.save_private(f, data)
    record('baseline', data)


def main_phase():
    common.require_device()
    out = {}
    if PROBE not in adb_shell(f'pm list packages {PROBE}'):
        common.adb('install', '-r', ROOT / 'out/probe.apk', timeout=120)
    helper_pid = adb_shell("pgrep -f '^app_process / dev[.]lantern[.]helper[.]Main'").strip()
    out['helper_pid_before'] = helper_pid
    t0 = mark('s9-main-start')
    with Session(f'size={SIZE}', f'dpi={DPI}', f'flags={LANTERN_FLAGS}', f'pkg={SETTINGS}') as s:
        d = s.display
        out['display'] = d
        time.sleep(2.5)
        out['top_activity'] = top_activity(d)
        ui = Ui()
        try:
            # Q1 / Q4: connect with flags 0 (uiautomator's default) and time everything.
            r = ui.cmd('connect 0')
            out['q1_connect'] = ev(r, 'connected') or ev(r, 'connect_failed')
            out['q4_during'] = {'settings': table(),
                                'a11y': adb_shell("dumpsys accessibility | grep -i -E 'uiautomation|Bound services|Enabled services|touchExploration'")[:1500]}
            raw('a11y_during_flags0.txt', adb_shell('dumpsys accessibility'))
            raw('statusbar_during.txt', adb_shell('dumpsys statusbar'))
            r1 = ui.cmd(f'read {d}')
            r2 = ui.cmd(f'read {d}')
            out['q1_read1'] = ev(r1, 'read')
            out['q1_read2'] = ev(r2, 'read')
            out['q1_read1_host_ms'] = r1['host_ms']
            tree = ui.trees[-1]
            raw('tree_settings_top.json', json.dumps(tree, ensure_ascii=False, indent=1))
            out['q6_window_types'] = [(w['type'], w['display'], w['bounds']) for w in tree['windows']]
            # Q5: bounds vs a tap through `input -d`.
            label, node = find_target(tree)
            out['q5_target_found'] = label is not None
            if node:
                b = node['b']
                out['q5_bounds'] = b
                out['q5_bounds_in_window'] = node.get('bw', 'same')
                cx, cy = (b[0] + b[2]) // 2, (b[1] + b[3]) // 2
                before = top_activity(d)
                adb_shell(f'input -d {d} tap {cx} {cy}')
                time.sleep(1.5)
                after = top_activity(d)
                rr = ui.cmd(f'read {d}')
                sub = ui.trees[-1]
                out['q5_tap'] = {'centre': [cx, cy], 'activity_before': before, 'activity_after': after,
                                 'subpage_has_label': title_has(sub, label), 'subpage_nodes': ev(rr, 'read')['nodes']}
                adb_shell(f'input -d {d} keyevent 4')
                time.sleep(1.5)
                rb = ui.cmd(f'read {d}')
                back = ui.trees[-1]
                out['q5_back'] = {'activity': top_activity(d), 'nodes': ev(rb, 'read')['nodes'],
                                  'target_again': find_target(back)[0] == label}
                # Q6: ACTION_CLICK through performAction on the same entry (ids from this read).
                _, node2 = find_target(back)
                rc = ui.cmd(f'click {node2["id"]}')
                time.sleep(1.5)
                rr2 = ui.cmd(f'read {d}')
                out['q6_click'] = {'event': ev(rc, 'click'), 'activity_after': top_activity(d),
                                   'subpage_has_label': title_has(ui.trees[-1], label)}
                adb_shell(f'input -d {d} keyevent 4')
                time.sleep(1.5)
                rb2 = ui.cmd(f'read {d}')
                out['q6_back'] = {'activity': top_activity(d), 'nodes': ev(rb2, 'read')['nodes']}
            rf = ui.cmd(f'focus {d}')
            out['q6_focus_settings'] = [e for e in rf['events'] if e]
            # Q8: panel off (the helper's SurfaceControl call), read, panel on.
            out['q8_wake_before'] = adb_shell("dumpsys power | grep -m1 mWakefulness=").strip()
            try:
                out['q8_panel_off'] = s.command('panel off')
                time.sleep(1.0)
                r8 = ui.cmd(f'read {d}')
                out['q8_read_panel_off'] = ev(r8, 'read')
                out['q8_wake_during'] = adb_shell("dumpsys power | grep -m1 mWakefulness=").strip()
            finally:
                s.command('panel on')
            out['q8_wake_after'] = adb_shell("dumpsys power | grep -m1 mWakefulness=").strip()
            # Q6: the probe's own activity, whose EditText takes focus.
            s.command(f'launch {PROBE}')
            time.sleep(2.0)
            rp = ui.cmd(f'read {d}')
            out['q6_probe_read'] = ev(rp, 'read')
            raw('tree_probe.json', json.dumps(ui.trees[-1], ensure_ascii=False, indent=1))
            rf2 = ui.cmd(f'focus {d}')
            out['q6_focus_probe'] = [e for e in rf2['events'] if e]
            # Q1: disconnect, then flags 1 (DONT_SUPPRESS) and 5 (+ NOT_ACCESSIBILITY_TOOL).
            rd = ui.cmd('disconnect')
            out['q1_disconnect'] = ev(rd, 'disconnected')
            for flags in (1, 5, 2):
                rcn = ui.cmd(f'connect {flags}')
                c = ev(rcn, 'connected') or ev(rcn, 'connect_failed')
                rr = ui.cmd(f'read {d}')
                out[f'q4_flags{flags}'] = {'connect': c, 'read': ev(rr, 'read'), 'read_err': rr['err'],
                                           'settings_same': table() == out['q4_during']['settings']}
                raw(f'a11y_during_flags{flags}.txt', adb_shell('dumpsys accessibility'))
                ui.cmd('disconnect')
            out['q4_after'] = {'settings': table()}
        finally:
            ui.close()
    out['helper_pid_after'] = adb_shell("pgrep -f '^app_process / dev[.]lantern[.]helper[.]Main'").strip()
    lines = logcat_since(t0, 'logcat_main.txt')
    out['logcat_interesting'] = interesting(lines)[:80]
    out['logcat_lantern_tag'] = sum(1 for l in lines if re.search(r'\s[IWE] lantern\s*:', l))
    record('main', out)


def clash_phase():
    common.require_device()
    out = {}
    t0 = mark('s9-clash-start')
    assert not adb_shell("pidof uiautomator").strip(), 'a uiautomator is already running'
    with Session(f'size={SIZE}', f'dpi={DPI}', f'flags={LANTERN_FLAGS}', f'pkg={SETTINGS}') as s:
        d = s.display
        time.sleep(2.5)
        # A: another tool holds it (`uiautomator events`, output discarded on the phone).
        other = subprocess.Popen([ADB, '-s', SERIAL, 'shell', 'uiautomator events > /dev/null 2>&1'],
                                 stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        time.sleep(3.0)
        other_pid = adb_shell("pidof uiautomator").strip()
        out['a_other_pid'] = other_pid
        out['a_a11y_enabled_while_other'] = sh('settings', 'get', 'secure', 'accessibility_enabled').strip()
        ui = Ui()
        try:
            r = ui.cmd('connect 0')
            out['a_ours_connect'] = ev(r, 'connected') or ev(r, 'connect_failed')
            out['a_ours_connect_cause'] = ev(r, 'connect_failed_cause')
            rr = ui.cmd(f'read {d}')
            out['a_ours_read_err'] = rr['err']
            out['a_other_alive_after'] = adb_shell("pidof uiautomator").strip() == other_pid != ''
            out['a_ours_process_alive'] = ui.p.poll() is None
            # B: `uiautomator dump` while the other tool holds it, for its error text.
            out['a_dump_while_other'] = adb_shell('uiautomator dump /data/local/tmp/s9-dump.xml; echo exit=$?', timeout=60).strip()[-300:]
            adb_shell('rm -f /data/local/tmp/s9-dump.xml')
            # Release: end the other tool, then how fast ours can attach.
            adb_shell(f'kill {other_pid}') if other_pid else None
            other.wait(timeout=10)
            tk = time.monotonic()
            attempts = 0
            while True:
                attempts += 1
                r = ui.cmd('connect 0')
                if ev(r, 'connected'):
                    break
                if time.monotonic() - tk > 15:
                    break
                time.sleep(0.1)
            out['a_after_other_ends'] = {'attempts': attempts, 'ms': round((time.monotonic() - tk) * 1000),
                                         'connected': ev(r, 'connected')}
            rr = ui.cmd(f'read {d}')
            out['a_read_after'] = ev(rr, 'read')
            # C: the reverse: ours connected, the other tool runs `uiautomator dump`.
            tdump = time.monotonic()
            out['c_dump_while_ours'] = adb_shell('uiautomator dump /data/local/tmp/s9-dump2.xml; echo exit=$?', timeout=60).strip()[-300:]
            out['c_dump_ms'] = round((time.monotonic() - tdump) * 1000)
            out['c_dump_file_exists'] = 'yes' in adb_shell('[ -f /data/local/tmp/s9-dump2.xml ] && echo yes')
            adb_shell('rm -f /data/local/tmp/s9-dump2.xml')
            rr = ui.cmd(f'read {d}')
            out['c_ours_read_after_dump'] = ev(rr, 'read') or rr['err']
            ui.cmd('disconnect')
            # D: `uiautomator dump` just finished, then ours.
            out['d_dump_alone'] = adb_shell('uiautomator dump /data/local/tmp/s9-dump.xml; echo exit=$?', timeout=60).strip()[-120:]
            adb_shell('rm -f /data/local/tmp/s9-dump.xml')
            r = ui.cmd('connect 0')
            out['d_ours_right_after_dump'] = ev(r, 'connected') or ev(r, 'connect_failed')
            # E: kill -9 of ours while connected, then a fresh process connects.
            pid = ui.pid
            tk = time.monotonic()
            out['e_a11y_enabled_before_kill'] = sh('settings', 'get', 'secure', 'accessibility_enabled').strip()
            adb_shell(f'kill -9 {pid}')
            polls = []
            while time.monotonic() - tk < 10:
                v = sh('settings', 'get', 'secure', 'accessibility_enabled').strip()
                polls.append((round((time.monotonic() - tk) * 1000), v))
                if v == '0':
                    break
            out['e_a11y_enabled_after_kill'] = polls
            out['e_registered_after_kill'] = adb_shell("dumpsys accessibility | grep -c 'Ui Automation'").strip()
        finally:
            ui.close()
        ui2 = Ui()
        try:
            attempts = 0
            t2 = time.monotonic()
            while True:
                attempts += 1
                r = ui2.cmd('connect 0')
                if ev(r, 'connected') or time.monotonic() - t2 > 15:
                    break
                time.sleep(0.1)
            out['e_after_kill9'] = {'attempts': attempts, 'since_kill_ms': round((time.monotonic() - tk) * 1000),
                                    'connect': ev(r, 'connected') or ev(r, 'connect_failed')}
            rr = ui2.cmd(f'read {d}')
            out['e_read'] = ev(rr, 'read')
            rd = ui2.cmd('disconnect')
            out['e_disconnect'] = ev(rd, 'disconnected')
            out['e_a11y_enabled_after_disconnect'] = sh('settings', 'get', 'secure', 'accessibility_enabled').strip()
            # F: after a clean disconnect, the other tool works again.
            out['f_dump_after_ours_released'] = adb_shell('uiautomator dump /data/local/tmp/s9-dump.xml; echo exit=$?', timeout=60).strip()[-120:]
            adb_shell('rm -f /data/local/tmp/s9-dump.xml')
        finally:
            ui2.close()
    out['strays'] = adb_shell("pidof uiautomator; pgrep -f 'dev[.]lantern[.]probeshell'").strip()
    lines = logcat_since(t0, 'logcat_clash.txt')
    out['logcat_interesting'] = interesting(lines)[:80]
    record('clash', out)


def sync_phase():
    common.require_device()
    out = {}
    # As the probe always ran (no repeat, IDR every 1 s), then as the helper's Encoder is configured.
    for name, extra in (('probe_default', ()), ('helper_like', ('repeat_us=100000', 'iframe=10'))):
        out[name] = sync_run(*extra)
    record('sync', out)


def sync_run(*extra):
    out = {}
    with Session(f'size={SIZE}', f'dpi={DPI}', f'flags={LANTERN_FLAGS}', f'pkg={SETTINGS}', *extra) as s:
        d = s.display
        time.sleep(2.5)
        out['start_bufs'] = [common.parse_event(l) for l in s.lines if l.startswith('event=video_buf')]
        out['drain_errors'] = [l for l in s.lines if l.startswith('ERR drain')]
        for i in range(3):
            n = len(s.lines)
            s.command('sync')
            time.sleep(1.5)
            idle = [common.parse_event(l) for l in s.lines[n:] if l.startswith('event=video_buf')]
            if not idle:
                # Static screen: the encoder gets no new input; make the content change.
                adb_shell(f'input -d {d} swipe 360 1000 360 900 150')
                time.sleep(1.5)
            evs = [common.parse_event(l) for l in s.lines[n:] if l.startswith('event=video_buf')]
            out[f'sync{i}'] = {'key_without_content_change': bool(idle), 'bufs': evs}
            adb_shell(f'input -d {d} swipe 360 900 360 1000 150')
            time.sleep(1.0)
    return out


def cleanup():
    out = {}
    out['strays_before'] = adb_shell("pidof uiautomator; pgrep -f 'dev[.]lantern[.]probeshell'").strip()
    for pid in adb_shell("pgrep -f 'dev[.]lantern[.]probeshell[.]Main'").split():
        adb_shell(f'kill {pid}')
    if PROBE in adb_shell(f'pm list packages {PROBE}'):
        out['uninstall'] = common.adb('uninstall', PROBE, check=False).strip()
    for f in SPIKE_FILES:
        adb_shell(f'rm -f /data/local/tmp/{f}')
    # ART creates an empty dalvik-cache/arm64 next to the probe's classpath (S9 run, 21:34). Remove it
    # only if the baseline didn't have it, and only while empty (rmdir refuses otherwise).
    base = json.loads((ROOT / 'raw' / 's9_baseline.json').read_text())
    if 'dalvik-cache' not in base['tmp']:
        out['dalvik_cache'] = adb_shell('rmdir /data/local/tmp/dalvik-cache/arm64 /data/local/tmp/dalvik-cache; echo rc=$?').strip()
    record('cleanup', out)


def check():
    base = json.loads((ROOT / 'raw' / 's9_baseline.json').read_text())
    now = {'settings': table(), 'tmp': tmp_list(), 'displays': display_counts(),
           'app_process': app_processes(), 'lantern_status': lantern_status(),
           'probe_installed': PROBE in adb_shell(f'pm list packages {PROBE}'),
           'strays': adb_shell("pidof uiautomator; pgrep -f 'dev[.]lantern[.]probeshell'").strip()}
    rows = []
    for k, v in base['settings'].items():
        rows.append((k, v, now['settings'][k], 'same' if v == now['settings'][k] else 'DIFFERENT'))
    print(f"{'setting':45} {'before':40} {'after':40}")
    for r in rows:
        print(f'{r[0]:45} {r[1][:40]:40} {r[2][:40]:40} {r[3]}')
    res = {'table': rows, 'tmp_before': base['tmp'], 'tmp_after': now['tmp'],
           'tmp_same': base['tmp'] == now['tmp'], 'displays_before': base['displays'],
           'displays_after': now['displays'], 'app_process_before': base['app_process'],
           'app_process_after': now['app_process'], 'status_before': base['lantern_status'],
           'status_after': now['lantern_status'], 'probe_installed': now['probe_installed'],
           'strays': now['strays']}
    record('check', res)


if __name__ == '__main__':
    {'baseline': baseline, 'main': main_phase, 'clash': clash_phase, 'sync': sync_phase,
     'cleanup': cleanup, 'check': check}[sys.argv[1]]()
