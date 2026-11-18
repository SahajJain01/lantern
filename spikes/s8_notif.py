"""S8: notification listener in the background, click through a trampoline onto a virtual display.

Phases (run in this order; each appends to spikes/raw/s8_<run>/result.json):
  moto            passive only: install probe, grant, read, revoke, uninstall (Motorola rules)
  xiaomi-grant    install both probes, grant while dozing/keyguard, measure connect
  xiaomi-bg       background delivery (dozing + keyguard, forced deep idle), fields, OTP text
  xiaomi-kill     am kill / pm install -r / am force-stop: grant kept? rebind time?
  xiaomi-click    wake, Lantern display with no probe activity anywhere, listener vs trampoline sends
  xiaomi-cleanup  revoke, uninstall, remove spike files
  check SERIAL    before/after table against spikes/raw/s8_baseline

Privacy: only the probe packages and com.android.shell are logged by key/package/text. Other apps
appear as flags, lengths and counts. Raw dumpsys output stays in the git-ignored spikes/raw/.
"""
import json
import re
import subprocess
import sys
import time
from pathlib import Path
import common
from common import ROOT, ADB

XIAOMI, MOTO = '20e9318', 'ZD222LMDFV'
PROBE, OTHER = 'dev.lantern.probe', 'dev.lantern.probe.other'
NLS = PROBE + '/.ProbeNls'
NLS_FULL = PROBE + '/dev.lantern.probe.ProbeNls'
LANTERN_FLAGS = ('PUBLIC,PRESENTATION,OWN_CONTENT_ONLY,SUPPORTS_TOUCH,ROTATES_WITH_CONTENT,'
                 'DESTROY_CONTENT_ON_REMOVAL,TRUSTED,OWN_DISPLAY_GROUP,ALWAYS_UNLOCKED,'
                 'TOUCH_FEEDBACK_DISABLED,OWN_FOCUS')
BASE = ROOT / 'raw' / 's8_baseline'
KEYS = (('secure', 'enabled_notification_listeners'), ('global', 'stay_on_while_plugged_in'),
        ('secure', 'default_input_method'), ('secure', 'enabled_input_methods'))


def use(serial):
    common.SERIAL = serial


def adb(*a, check=True, timeout=60):
    return common.adb(*a, check=check, timeout=timeout)


def sh(*a, **kw):
    return common.shell(*a, **kw)


def run_dir():
    cur = ROOT / 'raw' / 's8_current'
    if cur.exists():
        return Path(cur.read_text().strip())
    d = ROOT / 'raw' / f's8_{time.time_ns()}'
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


def events():
    """Probe-tag logcat lines with the phone's wall clock (epoch seconds)."""
    out = adb('logcat', '-d', '-v', 'epoch', '-s', 'LanternProbe:I')
    evs = []
    for line in out.splitlines():
        m = re.match(r'\s*(\d+\.\d+)\s', line)
        e = common.parse_event(line)
        if m and e:
            e['t'] = float(m.group(1))
            evs.append(e)
    return evs


_marks = [0]


def mark(name):
    """Xiaomi only: writes a timestamped mark into the probe tag and returns its phone epoch."""
    _marks[0] += 1
    nonce = f'{name}-{time.time_ns()}'
    sh('log', '-t', 'LanternProbe', f'event=mark name={nonce}')
    for _ in range(20):
        for e in reversed(events()):
            if e.get('event') == 'mark' and e.get('name') == nonce:
                return e['t']
        time.sleep(.1)
    raise RuntimeError('mark not seen')


def wait(pred, after, timeout=10, poll=.25):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        for e in events():
            if e['t'] >= after and pred(e):
                return e
        time.sleep(poll)
    return None


def ms(e, t0):
    return None if e is None else round((e['t'] - t0) * 1000)


def setting(ns, key):
    return sh('settings', 'get', ns, key)


def probe_cmd(cmd, **extras):
    args = ['am', 'broadcast', '--user', '0', '-n', PROBE + '/.CmdReceiver', '--es', 'cmd', cmd]
    for k, v in extras.items():
        args += ['--ei' if isinstance(v, int) else '--es', k, str(v)]
    out = sh(*args)
    if 'result=0' not in out:
        raise RuntimeError(out)
    return out


def other_cmd(cmd, **extras):
    args = ['am', 'broadcast', '--user', '0', '--include-stopped-packages', '-n', OTHER + '/.OtherReceiver',
            '--es', 'cmd', cmd]
    for k, v in extras.items():
        args += ['--ei' if isinstance(v, int) else '--es', k, str(v)]
    out = sh(*args)
    if 'result=0' not in out:
        raise RuntimeError(out)
    return out


def pkg_state(pkg):
    out = sh('dumpsys', 'package', pkg, check=False)
    m = re.search(r'User 0:.*', out)
    line = m.group(0) if m else ''
    keep = {k: v for k, v in re.findall(r'(stopped|notLaunched|installed|enabled)=(\w+)', line)}
    inst = re.findall(r'(installerPackageName|installInitiatingPackageName|packageSource)=(\S+)', out)
    return {**keep, **dict(inst)}


def listener_lines(text, needle=PROBE):
    sec = text.split('Notification listeners:', 1)[-1].split('NotificationListenerStats', 1)[0]
    return [l.strip() for l in sec.splitlines() if needle in l]


def power():
    p = sh('dumpsys', 'power')
    w = re.search(r'mWakefulness=(\w+)', p)
    kg = re.search(r'isKeyguardShowing=(\w+)', sh('dumpsys', 'window'))
    di = sh('dumpsys', 'deviceidle')
    st = re.search(r'mState=(\w+)', di)
    return {'wakefulness': w and w.group(1), 'keyguard_showing': kg and kg.group(1), 'deviceidle': st and st.group(1)}


def probe_activities():
    """ActivityRecords of either probe package, per display (pkg/class only, ours)."""
    out = sh('dumpsys', 'activity', 'activities')
    recs = []
    disp = None
    for l in out.splitlines():
        m = re.match(r'Display #(\d+)', l.strip())
        if m:
            disp = int(m.group(1))
        m = re.search(r'ActivityRecord\{\S+ \S+ (dev\.lantern\.probe(?:\.other)?/\S+) t(\d+)', l)
        if m and l.strip().startswith('* Hist'):
            recs.append({'display': disp, 'activity': m.group(1), 'task': int(m.group(2))})
    return recs


def recents_probe():
    out = sh('dumpsys', 'activity', 'recents')
    return [l.strip() for l in out.splitlines() if 'dev.lantern.probe' in l and ('Recent #' in l or 'realActivity' in l)]


def bal_lines(t0):
    out = adb('logcat', '-d', '-v', 'epoch', '-b', 'main,system,events', '-T', f'{t0 - 0.5:.3f}')
    pat = re.compile(r'Background activity|BAL|balAllow|Abort background|backgroundActivityStart|bal_|START u0.*dev\.lantern\.probe\.other', re.I)
    return [l for l in out.splitlines() if pat.search(l) and ('dev.lantern' in l or 'BAL' in l or 'Background' in l)][:40]


def posted(after, pkg, timeout=10, **match):
    return wait(lambda e: e.get('event') == 'posted' and e.get('pkg') == pkg and all(str(match[k]) in str(e.get(k)) for k in match), after, timeout)


# --------------------------------------------------------------------------------------------- moto
def moto():
    """Allowed: adb install/uninstall dev.lantern.probe*, allow/disallow_listener, dumpsys, settings get, logcat -d probe tag."""
    use(MOTO)
    before = setting('secure', 'enabled_notification_listeners')
    res = {'before_listeners_len': len(before), 'host_t_install': time.time()}
    res['install'] = subprocess.run([ADB, '-s', MOTO, 'install', str(ROOT / 'out/probe.apk')], capture_output=True, text=True, timeout=120).stdout.strip()
    res['pkg_after_install'] = pkg_state(PROBE)
    res['appops'] = [l.strip() for l in sh('dumpsys', 'appops', '--package', PROBE, check=False).splitlines() if 'RESTRICTED' in l.upper()]
    t0 = time.time()
    res['allow_out'] = sh('cmd', 'notification', 'allow_listener', NLS, '0', check=False).strip()
    after = setting('secure', 'enabled_notification_listeners')
    old = before.strip().split(':')
    new = after.strip().split(':')
    res['allow_effect'] = {'added': [x for x in new if x not in old], 'others_kept': all(x in new for x in old),
                           'others_order_kept': [x for x in new if x in old] == old,
                           'probe_index': new.index(NLS_FULL) if NLS_FULL in new else None, 'count': len(new)}
    conn = None
    end = time.monotonic() + 30
    while time.monotonic() < end and not conn:
        conn = next((e for e in events() if e.get('event') == 'nls_connected' and e['t'] >= t0 - 5), None)
        time.sleep(.5)
    res['connected'] = conn is not None
    res['connect_ms_host_clock'] = conn and round((conn['t'] - t0) * 1000)
    time.sleep(2)
    evs = events()
    res['summary'] = next((e for e in evs if e.get('event') == 'active_summary' and e.get('why') == 'connect'), None)
    res['active_other_rows'] = [{k: e[k] for k in e if k not in ('t', 'elapsed_ms', 'event')} for e in evs if e.get('event') == 'active_other']
    res['pkg_after_connect'] = pkg_state(PROBE)
    dn = sh('dumpsys', 'notification')
    raw('moto-dumpsys-notification.txt', dn)
    res['listener_lines'] = listener_lines(dn)
    res['records_by_user'] = {u: n for u, n in _records_by_user(dn).items()}
    dp = sh('dumpsys', 'device_policy', check=False)
    raw('moto-dumpsys-device_policy.txt', dp)
    res['device_policy_cross_profile'] = [re.sub(r'=.*', '=<redacted list>', l.strip()) + f' (items={_count_items(l)})'
                                          for l in dp.splitlines() if re.search(r'ermittedCrossProfileNotificationListeners|ermittedNotificationListener', l)]
    res['device_locked'] = [l.strip() for l in sh('dumpsys', 'trust').splitlines() if 'deviceLocked' in l]
    res['wakefulness'] = re.search(r'mWakefulness=(\w+)', sh('dumpsys', 'power')).group(1)
    res['disallow_out'] = sh('cmd', 'notification', 'disallow_listener', NLS, '0', check=False).strip()
    time.sleep(1)
    restored = setting('secure', 'enabled_notification_listeners')
    res['listeners_byte_identical_after_disallow'] = restored == before
    dn2 = sh('dumpsys', 'notification')
    raw('moto-dumpsys-notification-after-disallow.txt', dn2)
    res['listener_lines_after_disallow'] = listener_lines(dn2)
    raw('moto-probe-events.log', adb('logcat', '-d', '-v', 'epoch', '-s', 'LanternProbe:I'))
    res['uninstall'] = subprocess.run([ADB, '-s', MOTO, 'uninstall', PROBE], capture_output=True, text=True, timeout=60).stdout.strip()
    time.sleep(1)
    res['listeners_byte_identical_after_uninstall'] = setting('secure', 'enabled_notification_listeners') == before
    dn3 = sh('dumpsys', 'notification')
    res['listener_lines_after_uninstall'] = listener_lines(dn3)
    record('moto', res)


def _records_by_user(dn):
    counts = {}
    for m in re.finditer(r'NotificationRecord\(0x[0-9a-f]+: pkg=\S+ user=UserHandle\{(-?\d+)\}', dn):
        counts[m.group(1)] = counts.get(m.group(1), 0) + 1
    return counts


def _count_items(line):
    v = line.split('=', 1)[-1].strip()
    if v in ('', 'null', '[]', '{}'):
        return 0
    return len([x for x in re.split(r'[,\s]+', v.strip('[]{}')) if x])


# ------------------------------------------------------------------------------------------- xiaomi
def x_grant():
    use(XIAOMI)
    res = {'power_before': power()}
    for apk in ('probe.apk', 'probe-other.apk'):
        res['install_' + apk] = subprocess.run([ADB, '-s', XIAOMI, 'install', str(ROOT / 'out' / apk)], capture_output=True, text=True, timeout=120).stdout.strip()
    res['pkg_before_grant'] = pkg_state(PROBE)
    res['appops_restricted'] = sh('cmd', 'appops', 'get', PROBE, 'ACCESS_RESTRICTED_SETTINGS', check=False).strip()
    before = setting('secure', 'enabled_notification_listeners')
    t0 = mark('grant')
    res['allow_out'] = sh('cmd', 'notification', 'allow_listener', NLS, '0', check=False).strip()
    after = setting('secure', 'enabled_notification_listeners')
    res['listeners_immediately'] = after.strip()
    for _ in range(20):  # the Motorola run showed the setting write lags the in-memory grant
        if NLS_FULL in after:
            break
        time.sleep(.25)
        after = setting('secure', 'enabled_notification_listeners')
    res['listeners_before'], res['listeners_after'] = before.strip(), after.strip()
    c = wait(lambda e: e.get('event') == 'nls_connected', t0, 30)
    res['connect_ms'] = ms(c, t0)
    res['created_ms'] = ms(wait(lambda e: e.get('event') == 'nls_created', t0, 1), t0)
    time.sleep(1)
    res['summary'] = wait(lambda e: e.get('event') == 'active_summary' and e.get('why') == 'connect', t0, 3)
    res['pkg_after_connect'] = pkg_state(PROBE)
    res['other_pkg_state'] = pkg_state(OTHER)
    dn = sh('dumpsys', 'notification')
    raw('xiaomi-dumpsys-notification-after-grant.txt', dn)
    res['listener_lines'] = listener_lines(dn)
    res['power_after'] = power()
    record('xiaomi-grant', res)


def roundtrip(tag, nid, kind='chat'):
    """Other app posts then cancels; returns posted/removed latency."""
    t0 = mark(f'post-{tag}')
    other_cmd('post', id=nid, kind=kind, link=f'{tag}')
    p = posted(t0, OTHER, 10, text='S8MARK')
    t1 = mark(f'cancel-{tag}')
    other_cmd('cancel', id=nid)
    r = wait(lambda e: e.get('event') == 'removed' and e.get('pkg') == OTHER, t1, 10)
    return {'posted_ms': ms(p, t0), 'removed_ms': ms(r, t1), 'removed_reason': r and r.get('reason')}


def x_bg():
    use(XIAOMI)
    res = {'power': power(), 'probe_activities': probe_activities()}
    sh('pm', 'grant', '--user', '0', OTHER, 'android.permission.POST_NOTIFICATIONS')
    res['dozing_keyguard'] = [roundtrip(f'bg{i}', 1) for i in range(3)]
    # Shell's own test notification (package com.android.shell); the listener cancels it.
    t0 = mark('shellpost')
    sh('cmd', 'notification', 'post', '-t', 'S8 shell', 's8tag', 'S8MARK shell test')
    p = posted(t0, 'com.android.shell', 10, text='S8MARK')
    res['shell_posted_ms'] = ms(p, t0)
    if p:
        t1 = mark('shellcancel')
        probe_cmd('cancel', key=p['key'])
        r = wait(lambda e: e.get('event') == 'removed' and e.get('pkg') == 'com.android.shell', t1, 10)
        res['shell_listener_cancel'] = {'removed_ms': ms(r, t1), 'reason': r and r.get('reason')}
    # Fields of each notification class, and the OTP-looking text.
    fields = {}
    for nid, kind in enumerate(('chat', 'otp', 'progress', 'ongoing', 'silent', 'summary', 'nointent'), start=10):
        t0 = mark('kind-' + kind)
        other_cmd('post', id=nid, kind=kind)
        e = posted(t0, OTHER, 10, text='S8MARK')
        fields[kind] = e and {k: v for k, v in e.items() if k not in ('t', 'elapsed_ms', 'event', 'key', 'when')}
    res['fields'] = fields
    for nid in range(10, 17):
        other_cmd('cancel', id=nid)
    # Forced deep idle (the phone is charging, so it never idles by itself). Always unforced.
    try:
        res['force_idle'] = sh('dumpsys', 'deviceidle', 'force-idle', check=False).strip()
        res['power_forced'] = power()
        res['deep_idle'] = [roundtrip(f'idle{i}', 2) for i in range(2)]
    finally:
        res['unforce'] = sh('dumpsys', 'deviceidle', 'unforce', check=False).strip()
        res['power_after'] = power()
    record('xiaomi-bg', res)


def wait_bind(t0, timeout):
    c = wait(lambda e: e.get('event') == 'nls_connected', t0, timeout, poll=1)
    return ms(c, t0)


def pid(pkg):
    return sh('pidof', pkg, check=False).strip()


def x_kill():
    use(XIAOMI)
    res = {}
    before = setting('secure', 'enabled_notification_listeners').strip()
    p0 = pid(PROBE)
    t0 = mark('amkill')
    sh('am', 'kill', '--user', '0', PROBE)
    time.sleep(3)
    res['am_kill'] = {'pid_before': p0, 'pid_after': pid(PROBE), 'reconnect_ms': ms(wait(lambda e: e.get('event') == 'nls_connected', t0, 1), t0),
                      'delivery': roundtrip('afterkill', 3)}
    t0 = mark('reinstall')
    res['reinstall_out'] = subprocess.run([ADB, '-s', XIAOMI, 'install', '-r', str(ROOT / 'out/probe.apk')], capture_output=True, text=True, timeout=120).stdout.strip()
    res['reinstall'] = {'reconnect_ms': wait_bind(t0, 60), 'grant_kept': setting('secure', 'enabled_notification_listeners').strip() == before,
                        'pid': pid(PROBE)}
    res['reinstall']['delivery'] = roundtrip('afterreinstall', 4)
    p0 = pid(PROBE)
    t0 = mark('forcestop')
    sh('am', 'force-stop', '--user', '0', PROBE)
    rc = wait_bind(t0, 90)
    res['force_stop'] = {'pid_before': p0, 'reconnect_ms': rc, 'pid_after': pid(PROBE),
                         'grant_kept': setting('secure', 'enabled_notification_listeners').strip() == before,
                         'pkg_state': pkg_state(PROBE)}
    if rc is None:
        # Not rebound by itself within 90 s: does a new notification or a re-grant bring it back?
        t1 = mark('post-after-forcestop')
        other_cmd('post', id=5, kind='chat', link='afterforcestop')
        res['force_stop']['posted_while_unbound'] = ms(posted(t1, OTHER, 5), t1)
        res['force_stop']['reconnect_after_post_ms'] = wait_bind(t1, 15)
        other_cmd('cancel', id=5)
        if res['force_stop']['reconnect_after_post_ms'] is None:
            t2 = mark('regrant')
            sh('cmd', 'notification', 'disallow_listener', NLS, '0')
            sh('cmd', 'notification', 'allow_listener', NLS, '0')
            res['force_stop']['regrant_reconnect_ms'] = wait_bind(t2, 30)
    res['force_stop']['delivery'] = roundtrip('afterforcestop2', 6)
    record('xiaomi-kill', res)


def tramp_start(display, key, cls='Trampoline', mode=1):
    return sh('am', 'start', '--user', '0', '--display', display, '-n', f'{PROBE}/.{cls}', '--es', 'key', key, '--ei', 'mode', mode, check=False).strip()


def landed(t0, link, timeout=8):
    e = wait(lambda e: e.get('event') in ('other_resumed', 'other_new_intent') and e.get('link') == link, t0, timeout)
    return e and {k: e[k] for k in ('event', 'display', 'task', 'link')}


def post_key(nid, link, creator_mode=0):
    t0 = mark(f'clickpost-{nid}')
    other_cmd('post', id=nid, kind='chat', link=link, creator_mode=creator_mode)
    p = posted(t0, OTHER, 10, text='S8MARK')
    if not p:
        raise RuntimeError('post not seen')
    return p['key']


def reset_other():
    sh('am', 'force-stop', '--user', '0', OTHER)
    time.sleep(1)


def x_click():
    from session import Session
    use(XIAOMI)
    res = {'power_before': power()}
    sh('input', 'keyevent', '224')
    time.sleep(1)
    sh('wm', 'dismiss-keyguard')
    time.sleep(2)
    res['power_awake'] = power()
    with Session('flags=' + LANTERN_FLAGS, 'pkg=none') as s:
        D = s.display
        res['display'] = D
        res['probe_activities_at_start'] = probe_activities()
        res['recents_at_start'] = recents_probe()
        # 5a: the listener itself sends (no activity of the probe anywhere).
        a = []
        for i, (sender, creator) in enumerate(((1, 0), (3, 0), (1, 1))):
            reset_other()
            link = f'A{i}'
            key = post_key(20 + i, link, creator)
            t0 = mark(f'5a-{i}')
            probe_cmd('fire', key=key, display=D, mode=sender, delay_ms=1500)
            a.append({'sender_mode': sender, 'creator_mode': creator, 'landed': landed(t0, link),
                      'pi': [{k: e.get(k) for k in ('event', 'code', 'error')} for e in events() if e['t'] >= t0 and e.get('event', '').startswith('pi_')],
                      'bal_log': bal_lines(t0)})
        res['5a_listener'] = a
        # 5b + 5e: shell starts a trampoline on D; it sends with launchDisplayId=D.
        b = []
        for i, (cls, sender) in enumerate((('Trampoline', 1), ('TrampolineTranslucent', 1), ('Trampoline', 0), ('TrampolineTranslucent', 0))):
            reset_other()
            link = f'B{i}'
            key = post_key(30 + i, link)
            t0 = mark(f'5b-{i}')
            out = tramp_start(D, key, cls, sender)
            got = landed(t0, link)
            time.sleep(1.5)
            b.append({'cls': cls, 'sender_mode': sender, 'am_start': out, 'landed': got,
                      'tramp': [{k: e.get(k) for k in ('event', 'display', 'task', 'error')} for e in events() if e['t'] >= t0 and (e.get('event', '').startswith('tramp') or e.get('event') == 'pi_error')],
                      'probe_activities_after': probe_activities(), 'recents_after': recents_probe(), 'bal_log': bal_lines(t0)})
        res['5b_trampoline'] = b
        # 6: does the clicked notification stay? Then the listener cancels it.
        reset_other()
        key = post_key(60, 'Q6')
        t0 = mark('q6')
        tramp_start(D, key)
        q6 = {'landed': landed(t0, 'Q6')}
        time.sleep(2)
        q6['removed_after_click'] = wait(lambda e: e.get('event') == 'removed' and e.get('key') == key, t0, 1) is not None
        q6['still_listed'] = key in sh('dumpsys', 'notification')
        t1 = mark('q6cancel')
        probe_cmd('cancel', key=key)
        r = wait(lambda e: e.get('event') == 'removed' and e.get('key') == key, t1, 10)
        q6['listener_cancel'] = {'removed_ms': ms(r, t1), 'reason': r and r.get('reason')}
        res['6_clearing'] = q6
        best_cls, best_mode = 'Trampoline', 1
        # 5c: the target app already has a task on D.
        reset_other()
        t0 = mark('5c-open')
        s.command('launch ' + OTHER)
        first = wait(lambda e: e.get('event') == 'other_resumed', t0, 8)
        key = post_key(40, 'C')
        t1 = mark('5c')
        tramp_start(D, key, best_cls, best_mode)
        res['5c_existing_task_on_D'] = {'opened_first': first and {k: first[k] for k in ('display', 'task', 'activity')}, 'landed': landed(t1, 'C'),
                                        'all': [{k: e.get(k) for k in ('event', 'display', 'task', 'activity', 'link')} for e in events() if e['t'] >= t1 and e.get('event', '').startswith('other_')],
                                        'probe_activities_after': probe_activities()}
        # 5d: the target app's only task is on display 0.
        reset_other()
        t0 = mark('5d-open')
        sh('am', 'start', '--user', '0', '--display', '0', '-n', OTHER + '/.OtherActivity')
        first = wait(lambda e: e.get('event') == 'other_resumed', t0, 8)
        key = post_key(50, 'Dd')
        t1 = mark('5d')
        tramp_start(D, key, best_cls, best_mode)
        time.sleep(2)
        res['5d_task_on_display0'] = {'opened_first': first and {k: first[k] for k in ('display', 'task', 'activity')}, 'landed': landed(t1, 'Dd'),
                                      'all': [{k: e.get(k) for k in ('event', 'display', 'task', 'activity', 'link')} for e in events() if e['t'] >= t1 and e.get('event', '').startswith('other_')],
                                      'probe_activities_after': probe_activities(), 'bal_log': bal_lines(t1)}
        reset_other()
        raw('xiaomi-activities-end.txt', sh('dumpsys', 'activity', 'activities'))
        raw('xiaomi-shell.log', '\n'.join(s.lines))
    res['displays_after_close'] = [l for l in sh('dumpsys', 'display').splitlines() if 'LanternProbe' in l][:5]
    res['power_after'] = power()
    raw('xiaomi-probe-events.log', adb('logcat', '-d', '-v', 'epoch', '-s', 'LanternProbe:I'))
    record('xiaomi-click', res)


def task_displays(tag):
    out = sh('dumpsys', 'activity', 'activities')
    raw(f'xiaomi-activities-{tag}.txt', out)
    return probe_activities()


def x_5d():
    """Re-run of 5d with snapshots: the first run saw onNewIntent on display 0 but the task on D 2 s later."""
    from session import Session
    use(XIAOMI)
    res = {'power_before': power()}
    sh('input', 'keyevent', '224')
    time.sleep(1)
    sh('wm', 'dismiss-keyguard')
    time.sleep(2)
    with Session('flags=' + LANTERN_FLAGS, 'pkg=none') as s:
        D = s.display
        res['display'] = D
        reps = []
        for rep in range(2):
            reset_other()
            t0 = mark(f'5d2-open-{rep}')
            sh('am', 'start', '--user', '0', '--display', '0', '-n', OTHER + '/.OtherActivity')
            first = wait(lambda e: e.get('event') == 'other_resumed', t0, 8)
            time.sleep(1)
            r = {'opened_first': first and {k: first[k] for k in ('display', 'task')}, 'before': task_displays(f'5d2-{rep}-before')}
            link = f'Dd{rep}'
            key = post_key(70 + rep, link)
            t1 = mark(f'5d2-{rep}')
            r['am_start'] = tramp_start(D, key)
            time.sleep(.5)
            r['after_0_5s'] = task_displays(f'5d2-{rep}-0.5s')
            time.sleep(3)
            r['after_3_5s'] = task_displays(f'5d2-{rep}-3.5s')
            r['events'] = [{k: e.get(k) for k in ('event', 'display', 'task', 'link')} for e in events() if e['t'] >= t1 and e.get('event', '').startswith('other_')]
            r['bal_log'] = [re.sub(r'\s+', ' ', l)[30:330] for l in bal_lines(t1)]
            r['display0_focus'] = [l.strip() for l in sh('dumpsys', 'window', 'displays').splitlines() if 'mFocusedApp' in l or 'mCurrentFocus' in l][:6]
            reps.append(r)
        res['reps'] = reps
        reset_other()
    res['displays_after_close'] = [l for l in sh('dumpsys', 'display').splitlines() if 'LanternProbe' in l][:5]
    record('xiaomi-5d-rerun', res)


def x_cleanup():
    use(XIAOMI)
    res = {}
    sh('am', 'force-stop', '--user', '0', OTHER, check=False)
    res['disallow'] = sh('cmd', 'notification', 'disallow_listener', NLS, '0', check=False).strip()
    for p in (PROBE, OTHER):
        res['uninstall_' + p] = subprocess.run([ADB, '-s', XIAOMI, 'uninstall', p], capture_output=True, text=True, timeout=60).stdout.strip()
    sh('rm', '-f', '/data/local/tmp/lantern-probe.jar', '/data/local/tmp/lantern-probe-scrcpy.jar', check=False)
    raw('xiaomi-probe-events-final.log', adb('logcat', '-d', '-v', 'epoch', '-s', 'LanternProbe:I'))
    record('xiaomi-cleanup', res)


def check(serial):
    use(serial)
    before = (BASE / f'{serial}.before.txt').read_text()
    rows = []
    for ns, k in KEYS:
        now = sh('settings', 'get', ns, k)
        od = subprocess.run(['od', '-c'], input=now.encode(), capture_output=True).stdout.decode()
        blk = before.split(f'== {ns} {k}\n', 1)[1].split('\n== ', 1)[0]
        rows.append((f'{ns}/{k}', 'same' if od.strip() == blk.strip() else 'DIFFERENT', len(now.rstrip('\n'))))
    pk = [l for l in sh('pm', 'list', 'packages', check=False).splitlines() if 'dev.lantern' in l]
    tmp = [l for l in sh('ls', '/data/local/tmp', check=False).split() if 'probe' in l]
    disp = [l.strip() for l in sh('dumpsys', 'display').splitlines() if 'LanternProbe' in l][:3]
    res = {'settings': rows, 'dev.lantern packages': pk, 'spike files in /data/local/tmp': tmp, 'LanternProbe displays': disp}
    record('check-' + serial, res)


if __name__ == '__main__':
    cmd = sys.argv[1]
    {'moto': moto, 'xiaomi-grant': x_grant, 'xiaomi-bg': x_bg, 'xiaomi-kill': x_kill, 'xiaomi-click': x_click, 'xiaomi-5d': x_5d,
     'xiaomi-cleanup': x_cleanup}.get(cmd, lambda: check(sys.argv[2]))()
