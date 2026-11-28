"""S12: what does the Motorola do after a keyboard is selected while Lantern's keyboard is still enabled?

Plan 2026-11-28 (restart and restore fixes), Task 4; the outcome picks row A, B, C or D above its Task 1
and the largest hand-back time T (`Journal.SETTLE_MS`).

  python3 spikes/s12_ime_restore.py <serial> baseline   passive: the three keyboard settings, `dumpsys
                                                        input_method` and /data/local/tmp, saved privately
  python3 spikes/s12_ime_restore.py <serial> handback   H4 (offline, on the saved dumpsys), then H1 and H2
                                                        (5 runs each) and H3 after every run that ended on
                                                        Lantern's keyboard; restores in a `finally`
  python3 spikes/s12_ime_restore.py <serial> restore    the three settings exactly as the baseline, verified
                                                        3 s later: AS FOUND or DEFAULT NOT HELD: reads <kind>
  python3 spikes/s12_ime_restore.py <serial> check      before/after table (`same` / `changed`) for the three
                                                        settings and /data/local/tmp
  python3 spikes/s12_ime_restore.py selftest            the pure parts, no phone

H1 (per run): `ime enable` + `ime set` Lantern's keyboard, wait 2 s; `ime set <baseline default>`; read
`default_input_method` every 100 ms for 3 s; write the baseline enabled list back (one quoted argument);
read every 100 ms for 2 s more. H2: as H1 while the companion's test screen (a text field) is focused on
display 0 (enabled by its TEST_ACTIVITY broadcast, disabled again in the `finally`). H3: one more `ime set
<baseline default>`, read every 100 ms for 3 s. Times are ms after the select command returned; every read
also keeps its time since Lantern's keyboard was selected, because the companion's ImeWatchdog switches away
from an unlinked Lantern keyboard on its own 5 s after the keyboard is created.

Phone rules: run the operator's shared-phone gate (kept outside the repository) before each phase. Every
subcommand reads `adb devices` first and refuses a serial that is not listed as `device`, before any
`adb -s`. `handback` checks all its guards before it changes anything (phone unlocked and awake; no Lantern
session: no journal file, no helper, `lantern status` not starting/ready/retrying/reconnecting, so
disconnect the phone in Lantern first and put that back afterwards; the baseline exists and the phone still
reads it; Lantern's keyboard is not enabled). No reboot, no sleep key, no input, nothing written to
/data/local/tmp. Every refusal prints `REFUSED: <why>` and exits 2.

Privacy: stdout carries kinds (`original`, `Lantern`, `other`), counts and `entry n of m` only; raw values
(keyboard ids, dumpsys) go through `common.save_private` into the git-ignored spikes/raw/s12_<serial>_<ns>/.
"""
import json
import math
import re
import shlex
import shutil
import signal
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path

import common
from common import ROOT, ADB

LANTERN = 'dev.lantern.companion/.LanternIme'  # ImeSetup.ID in android/helper
COMPANION = 'dev.lantern.companion'
TEST_SCREEN = COMPANION + '/.TestActivity'
JOURNAL = '/data/local/tmp/lantern-session.json'  # JournalStore.PATH in the helper
HELPER_PGREP = "pgrep -f '^app_process / dev[.]lantern[.]helper[.]Main'"
LIVE_STATES = ('starting', 'ready', 'retrying', 'reconnecting')
DEFAULT, ENABLED, HISTORY = 'default_input_method', 'enabled_input_methods', 'input_methods_subtype_history'
KEYS = (DEFAULT, ENABLED, HISTORY)
RUNS = 5
SELECTED_WAIT_S, FIRST_READS_S, LAST_READS_S, H3_READS_S, VERIFY_S = 2.0, 3.0, 2.0, 3.0, 3.0
READ_EVERY_S = 0.1
ROW_D_MS = 2000


class Refused(Exception):
    pass


class Stop(Exception):
    """Ends the runs early (the `finally` still restores)."""


# ---- pure parts (selftest covers them) ----------------------------------------------------------

def norm(ime_id):
    """`pkg/.Cls` and `pkg/pkg.Cls` are one keyboard; None/'null'/'' are none."""
    if ime_id is None:
        return None
    ime_id = ime_id.strip()
    if ime_id in ('', 'null'):
        return None
    pkg, sep, cls = ime_id.partition('/')
    if sep and cls.startswith('.'):
        cls = pkg + cls
    return f'{pkg}/{cls}' if sep else ime_id


def enabled_ids(value):
    """The keyboard ids of an `enabled_input_methods` value (`id[;subtype...]` joined by `:`), in order."""
    if norm(value) is None:
        return []
    return [norm(part.split(';', 1)[0]) for part in value.strip().split(':') if part.split(';', 1)[0]]


def kind(value, original):
    """`original`, `Lantern` or `other` (anything else, including no keyboard)."""
    v = norm(value)
    if v is not None and v == norm(original):
        return 'original'
    if v == norm(LANTERN):
        return 'Lantern'
    return 'other'


def parse_devices(out):
    """{serial: state} from `adb devices`."""
    states = {}
    for line in out.splitlines():
        parts = line.split()
        if len(parts) >= 2 and not line.startswith(('List of devices', '*')):
            states[parts[0]] = parts[1]
    return states


def device_refusal(serial, out):
    """None when `serial` is listed as `device`, else why not."""
    state = parse_devices(out).get(serial)
    if state == 'device':
        return None
    return f"{serial} is not listed by `adb devices` in state device ({state or 'not listed'})"


def parse_locked(trust):
    """`dumpsys trust`'s (current) user: True if deviceLocked=1, False if 0, None if not exactly one line."""
    hits = [m.group(1) for line in trust.splitlines() if '(current)' in line
            for m in [re.search(r'\bdeviceLocked=([01])\b', line)] if m]
    return None if len(hits) != 1 else hits[0] == '1'


def parse_wakefulness(power):
    m = re.search(r'\bmWakefulness=(\w+)', power)
    return m.group(1) if m else None


def live_session(status_json, serial):
    """The state `lantern status` lists `serial` in when it is one of LIVE_STATES, else None."""
    for phone in json.loads(status_json).get('phones', []) or []:
        if phone.get('serial') == serial and phone.get('state') in LIVE_STATES:
            return phone['state']
    return None


def classify(kinds):
    """The reads between a select and the enabled-list write: `clean` (no Lantern read), `stuck` (only
    Lantern reads), `returned` (Lantern after a non-Lantern read), `late` (Lantern first, then it left)."""
    if 'Lantern' not in kinds:
        return 'clean'
    if all(k == 'Lantern' for k in kinds):
        return 'stuck'
    seen_other = False
    for k in kinds:
        if k != 'Lantern':
            seen_other = True
        elif seen_other:
            return 'returned'
    return 'late'


def run_facts(run):
    """Derived numbers of one H1/H2 run. `reads` are (ms after the select, phase 'pre'|'post', kind)."""
    reads = run['reads']
    pre = [k for _, ph, k in reads if ph == 'pre']
    first = next((ms for ms, _, k in reads if k == 'Lantern'), None)
    back = None  # first Lantern read that follows a non-Lantern read, before the list write
    seen_other = False
    for ms, ph, k in reads:
        if ph != 'pre':
            break
        if k != 'Lantern':
            seen_other = True
        elif seen_other:
            back = ms
            break
    after_disable = False  # Lantern again after the list write, following a non-Lantern read
    prev = None
    for _, ph, k in reads:
        if ph == 'post' and k == 'Lantern' and prev not in (None, 'Lantern'):
            after_disable = True
        prev = k
    return {'class': classify(pre), 'first_lantern_ms': first, 'back_ms': back,
            'after_disable': after_disable, 'end': reads[-1][2] if reads else None}


def h3_facts(reads):
    """(held, end kind) of an H3 select: held = it left Lantern's keyboard and never came back."""
    kinds = [k for _, k in reads]
    if not kinds:
        return False, None
    held = kinds[-1] != 'Lantern' and classify(kinds) in ('clean', 'late')
    return held, kinds[-1]


def summarize(runs):
    """Counts per case for RESULTS.md (no ids)."""
    out = {}
    for case in ('H1', 'H2'):
        rs = [r for r in runs if r['case'] == case]
        facts = [run_facts(r) for r in rs if r['lantern_selected']]
        firsts = [f['first_lantern_ms'] for f in facts if f['first_lantern_ms'] is not None]
        h3 = [r['h3'] for r in rs if r.get('h3')]
        out[case] = {
            'runs': len(rs),
            'lantern_never_selected': sum(not r['lantern_selected'] for r in rs),
            'select_exit_nonzero': sum(r['select_rc'] != 0 for r in rs),
            'read_lantern_after_select': len(firsts),
            'first_ms_min': min(firsts) if firsts else None,
            'first_ms_max': max(firsts) if firsts else None,
            'classes': dict(sorted(Counter(f['class'] for f in facts).items())),
            'end_kinds': dict(sorted(Counter(f['end'] for f in facts).items())),
            'h3_runs': len(h3),
            'h3_held': sum(bool(h['held']) for h in h3),
            'h3_end_kinds': dict(sorted(Counter(h['end'] for h in h3).items())),
        }
    return out


def settle_ms(t_ms):
    """Row A's SETTLE_MS: the larger of 500 and twice T, rounded up to 100, at most 2000."""
    return min(2000, max(500, math.ceil(2 * t_ms / 100) * 100))


def suggest_row(runs):
    """(row, T ms or None, SETTLE_MS or None, why) for the plan's evidence-gated table."""
    valid = [r for r in runs if r['lantern_selected']]
    if not valid:
        return 'not run', None, None, "no run had Lantern's keyboard selected before the select"
    facts = [run_facts(r) for r in valid]
    h3 = [r['h3'] for r in valid if r.get('h3')]
    backs = [f['back_ms'] for f in facts if f['back_ms'] is not None]
    t = max(backs) if backs else None
    if any(f['after_disable'] for f in facts):
        return 'D', t, None, "Lantern's keyboard came back after it was no longer enabled"
    if t is not None and t > ROW_D_MS:
        return 'D', t, None, f'the hand-back came {t} ms after the select (over {ROW_D_MS})'
    if any(not h['held'] for h in h3):
        return 'D', t, None, "a second select once Lantern's keyboard was no longer enabled did not hold"
    if t is not None:
        return 'A', t, settle_ms(t), f'{len(backs)} of {len(valid)} runs went back to Lantern\'s keyboard'
    stuck = sum(f['class'] == 'stuck' for f in facts)
    if stuck:
        return 'B', None, 500, f'{stuck} of {len(valid)} runs never left Lantern\'s keyboard'
    return 'C', None, 500, 'not reproduced in any run'


def parse_ime_dump(text):
    """{normalized id: {field: value}} of the `InputMethod #N:` blocks of `dumpsys input_method`
    (repeated field names get `#2`, `#3`)."""
    entries, cur, indent = {}, None, None
    for line in text.splitlines():
        m = re.match(r'^(\s*)InputMethod #\d+:\s*$', line)
        if m:
            cur, indent = {}, len(m.group(1))
            continue
        if cur is None:
            continue
        if line.strip() and len(line) - len(line.lstrip()) <= indent:
            cur = None
            continue
        for key, val in re.findall(r'(\w+)=(\S*)', line):
            name, n = key, 2
            while name in cur:
                name, n = f'{key}#{n}', n + 1
            cur[name] = val
            if key == 'mId' and name == 'mId':
                entries[norm(val)] = cur
    return entries


def h4_fields(dump_text, enabled_value):
    """{'entry k of m': [field names]} in which entry k differs from the first enabled entry (names only,
    identity fields left out: those whose two values each carry their own package name)."""
    ids = enabled_ids(enabled_value)
    entries = parse_ime_dump(dump_text)
    if not ids:
        return {}
    first = entries.get(ids[0])
    out = {}
    for k, ime in enumerate(ids[1:], 2):
        label = f'entry {k} of {len(ids)}'
        other = entries.get(ime)
        if ime == norm(LANTERN):
            continue
        if first is None or other is None:
            out[label] = ['(not in dumpsys)']
            continue
        p1, p2 = ids[0].split('/')[0], ime.split('/')[0]
        names = []
        for f in sorted(first.keys() | other.keys()):
            a, b = first.get(f), other.get(f)
            if a == b:
                continue
            if a is not None and b is not None and p1 in a and p2 in b:
                continue
            names.append(f)
        out[label] = names
    return out


def run_line(run):
    """One printed line per run: kinds and numbers only."""
    f = run_facts(run)
    if not run['lantern_selected']:
        return f"{run['case']} run {run['n']}/{RUNS}: Lantern's keyboard was not selected; run not counted"
    lan = f"yes, first at {f['first_lantern_ms']} ms" if f['first_lantern_ms'] is not None else 'no'
    line = (f"{run['case']} run {run['n']}/{RUNS}: select exit {run['select_rc']}, read Lantern's after the "
            f"select: {lan}, reads {f['class']}, last read: {f['end']}")
    if run.get('test_screen_focused') is not None:
        line += f", test screen focused: {'yes' if run['test_screen_focused'] else 'no'}"
    if run.get('h3'):
        line += f"; H3 {'held' if run['h3']['held'] else 'NOT HELD'}, ended {run['h3']['end']}"
    return line


def table_rows(before, after):
    """[(row, 'same'|'changed'...)] for `check`; values never printed."""
    rows = [(k, 'same' if before['settings'].get(k) == after['settings'].get(k) else 'changed') for k in KEYS]
    b, a = set(before['tmp']), set(after['tmp'])
    rows.append(('/data/local/tmp', 'same' if a == b else f'changed (+{len(a - b)} -{len(b - a)})'))
    return rows


# ---- phone I/O ---------------------------------------------------------------------------------

def sh(cmd, timeout=30):
    """One `adb shell` with the whole command as one argument: (exit status, stdout + stderr)."""
    try:
        p = subprocess.run([ADB, '-s', common.SERIAL, 'shell', cmd], capture_output=True, text=True,
                           timeout=timeout)
    except subprocess.TimeoutExpired:
        raise RuntimeError('adb shell timed out') from None  # its message would quote the command (an id)
    return p.returncode, p.stdout + p.stderr


def out(cmd, timeout=30):
    rc, text = sh(cmd, timeout)
    if rc:
        raise RuntimeError(f'adb shell exit {rc}')
    return text


def get(key):
    v = out(f'settings get secure {key}').strip()
    return None if v == 'null' else v


def settings_now():
    return {k: get(k) for k in KEYS}


def put(key, value):
    """Writes one secure setting as found (an absent key is deleted, never written as null)."""
    if value is None:
        return sh(f'settings delete secure {key}')[0]
    return sh(f'settings put secure {key} {shlex.quote(value)}')[0]


def ime_set(ime_id):
    rc, text = sh(f'ime set {shlex.quote(ime_id)}')
    return rc, text


def read_for(seconds, original, t_ref, t_lan, phase=None):
    """Reads `default_input_method` every 100 ms for `seconds`: [(ms after t_ref, [phase,] kind)], and the
    raw values (private) with their ms since Lantern's keyboard was selected."""
    reads, raw = [], []
    start = time.monotonic()
    k = 0
    while True:
        due = start + k * READ_EVERY_S
        now = time.monotonic()
        if due - start > seconds:
            break
        if due > now:
            time.sleep(due - now)
        v = get(DEFAULT)
        t = time.monotonic()
        ms = round((t - t_ref) * 1000)
        reads.append((ms, phase, kind(v, original)) if phase else (ms, kind(v, original)))
        raw.append({'ms': ms, 'ms_since_lantern': round((t - t_lan) * 1000) if t_lan else None, 'value': v})
        k += 1
    return reads, raw


def locked():
    return parse_locked(out('dumpsys trust'))


def test_screen_focused():
    text = sh("dumpsys window | grep -E 'mCurrentFocus|mFocusedApp'")[1]
    return 'TestActivity' in text


def test_screen(on):
    rc, text = sh(f'am broadcast --user 0 -n {COMPANION}/.LinkReceiver -a {COMPANION}.TEST_ACTIVITY '
                  f'--es enabled {"true" if on else "false"}')
    return rc == 0 and 'result=1' in text


# ---- run directory -----------------------------------------------------------------------------

def pointer():
    return ROOT / 'raw' / f's12_current_{common.SERIAL}'


def run_dir():
    p = pointer()
    return Path(p.read_text().strip()) if p.exists() else None


def baseline_data():
    d = run_dir()
    if d is None or not (d / 'baseline.json').exists():
        raise Refused('no baseline for this phone; run `baseline` first')
    return d, json.loads((d / 'baseline.json').read_text())


def save(name, value):
    d = run_dir()
    common.save_private(d / f'{name}-{time.time_ns()}.json', value)


# ---- subcommands -------------------------------------------------------------------------------

def state():
    rc, tmp = sh('ls /data/local/tmp')
    if rc:
        raise RuntimeError('cannot list /data/local/tmp')
    return {'settings': settings_now(), 'tmp': sorted(tmp.split())}


def baseline():
    if pointer().exists():
        raise Refused(f'a baseline exists; remove spikes/raw/s12_current_{common.SERIAL} for a new run')
    s = state()
    dump = out('dumpsys input_method', timeout=60)
    d = ROOT / 'raw' / f's12_{common.SERIAL}_{time.time_ns()}'
    common.save_private(d / 'baseline.json', s)
    common.save_private(d / 'dumpsys-input_method.json', {'text': dump})
    pointer().write_text(str(d))
    pointer().chmod(0o600)
    ids = enabled_ids(s['settings'][ENABLED])
    dflt = norm(s['settings'][DEFAULT])
    where = f'entry {ids.index(dflt) + 1} of {len(ids)}' if dflt in ids else f'not among the {len(ids)} entries'
    print(f'his default is {where}')
    print(f"Lantern's keyboard enabled: {'yes' if norm(LANTERN) in ids else 'no'}")
    print(f"subtype history: {'set' if s['settings'][HISTORY] else 'absent'}; /data/local/tmp: {len(s['tmp'])} entries")
    print('saved under spikes/raw/ (private)')


def restore_state(base, quiet=False):
    """Puts the three settings back as the baseline (only what differs; the enabled list first, so the
    select happens with Lantern's keyboard no longer enabled), verifies 3 s later. True when as found."""
    want = base['settings']
    now = settings_now()
    did = []
    if now[ENABLED] != want[ENABLED]:
        did.append(('enabled', put(ENABLED, want[ENABLED])))
    if norm(get(DEFAULT)) != norm(want[DEFAULT]):
        did.append(('select', ime_set(want[DEFAULT])[0] if want[DEFAULT] else put(DEFAULT, None)))
    if get(HISTORY) != want[HISTORY]:
        did.append(('history', put(HISTORY, want[HISTORY])))
    time.sleep(VERIFY_S)
    after = settings_now()
    ok = True
    if norm(after[DEFAULT]) != norm(want[DEFAULT]):
        print(f'DEFAULT NOT HELD: reads {kind(after[DEFAULT], want[DEFAULT])}')
        ok = False
    for key, label in ((ENABLED, 'ENABLED LIST'), (HISTORY, 'SUBTYPE HISTORY')):
        if after[key] != want[key]:
            print(f'{label} NOT AS FOUND')
            ok = False
    if ok and not quiet:
        print('AS FOUND')
    if did and not quiet:
        print('restore wrote: ' + ', '.join(f'{w} (exit {rc})' for w, rc in did))
    return ok


def restore():
    _, base = baseline_data()
    if out(f'test -e {JOURNAL} && echo yes || echo no').strip() != 'no' or out(f'{HELPER_PGREP} || true').strip():
        raise Refused('a Lantern session is on the phone; its own restore owns the keyboard')
    restore_state(base)


def check():
    d, base = baseline_data()
    after = state()
    save('check', after)
    for row, verdict in table_rows(base, after):
        print(f'{row:32} {verdict}')


def guards(base):
    """Every handback precondition, read-only. Raises Refused."""
    if locked() is not False:
        raise Refused('the phone is locked (or its lock state cannot be read)')
    wake = parse_wakefulness(out('dumpsys power'))
    if wake != 'Awake':
        raise Refused(f'the phone is not awake ({wake})')
    if out(f'test -e {JOURNAL} && echo yes || echo no').strip() != 'no':
        raise Refused('a Lantern session journal is on the phone')
    if out(f'{HELPER_PGREP} || true').strip():
        raise Refused("Lantern's helper runs on the phone")
    lantern = shutil.which('lantern') or str(Path.home() / '.local/bin/lantern')
    try:
        p = subprocess.run([lantern, 'status'], capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise Refused(f'lantern status: {type(e).__name__}')
    if p.returncode == 0:
        try:
            st = live_session(p.stdout, common.SERIAL)
        except (ValueError, AttributeError, TypeError):
            raise Refused('lantern status: unexpected output')
        if st:
            raise Refused(f'lantern status lists this phone {st}; disconnect it in Lantern first')
    elif 'not running' not in p.stderr:
        raise Refused(f'lantern status exit {p.returncode}')
    if not out(f'pm path {COMPANION} || true').strip():
        raise Refused('the companion is not installed')
    if norm(LANTERN) not in {norm(x) for x in out('ime list -a -s').split()}:
        raise Refused("Lantern's keyboard is not listed by `ime list -a`")
    want = base['settings']
    if not want[DEFAULT] or not enabled_ids(want[ENABLED]):
        raise Refused('the baseline has no default or no enabled list')
    if norm(LANTERN) in enabled_ids(want[ENABLED]) or norm(want[DEFAULT]) == norm(LANTERN):
        raise Refused("Lantern's keyboard was enabled or selected at the baseline")
    now = settings_now()
    if norm(LANTERN) in enabled_ids(now[ENABLED]):
        raise Refused("Lantern's keyboard is enabled")
    if norm(now[DEFAULT]) != norm(want[DEFAULT]) or now[ENABLED] != want[ENABLED]:
        raise Refused('the keyboard settings differ from the baseline; run `restore` or a new baseline')


def one_run(case, n, base, raw):
    original, enabled = base['settings'][DEFAULT], base['settings'][ENABLED]
    if locked() is not False:
        raise Stop('the phone locked')
    run = {'case': case, 'n': n}
    rc_en = sh(f'ime enable {shlex.quote(LANTERN)}')[0]
    rc_set = ime_set(LANTERN)[0]
    t_lan = time.monotonic()
    time.sleep(SELECTED_WAIT_S)
    before = get(DEFAULT)
    run['lantern_selected'] = kind(before, original) == 'Lantern'
    if case == 'H2':
        run['test_screen_focused'] = test_screen_focused()
    rc, text = ime_set(original)
    t_sel = time.monotonic()
    run['select_rc'] = rc
    pre, raw_pre = read_for(FIRST_READS_S, original, t_sel, t_lan, 'pre')
    rc_list = put(ENABLED, enabled)
    post, raw_post = read_for(LAST_READS_S, original, t_sel, t_lan, 'post')
    run['reads'] = pre + post
    run['enable_rc'], run['lantern_set_rc'], run['list_rc'] = rc_en, rc_set, rc_list
    if run['lantern_selected'] and run['reads'][-1][2] == 'Lantern':
        rc3 = ime_set(original)[0]
        t3 = time.monotonic()
        r3, raw3 = read_for(H3_READS_S, original, t3, t_lan)
        held, end = h3_facts(r3)
        run['h3'] = {'select_rc': rc3, 'reads': r3, 'held': held, 'end': end}
    else:
        raw3 = []
    raw.append({'case': case, 'n': n, 'before_select': before, 'select_out': text, 'pre': raw_pre,
                'post': raw_post, 'h3': raw3})
    print(run_line(run), flush=True)
    return run


def handback():
    d, base = baseline_data()
    guards(base)  # nothing has changed before this returns
    dump = json.loads(next(d.glob('dumpsys-input_method.json')).read_text())['text']
    h4 = h4_fields(dump, base['settings'][ENABLED])
    for label, names in h4.items():
        print(f"H4 {label} differs from entry 1 in: {', '.join(names) or '(no field)'}")
    runs, raw = [], []
    screen_on = False
    try:
        for n in range(1, RUNS + 1):
            runs.append(one_run('H1', n, base, raw))
            if not restore_state(base, quiet=True):
                raise Stop('the phone did not read as found after a run')
        screen_on = True
        if not test_screen(True):
            raise Stop('the test screen could not be enabled')
        rc, _ = sh(f'am start --user 0 --display 0 -n {TEST_SCREEN}')
        end = time.monotonic() + 5
        while not test_screen_focused():
            if time.monotonic() > end:
                raise Stop(f'the test screen is not focused on display 0 (am start exit {rc})')
            time.sleep(0.3)
        for n in range(1, RUNS + 1):
            runs.append(one_run('H2', n, base, raw))
            if not restore_state(base, quiet=True):
                raise Stop('the phone did not read as found after a run')
    except Stop as e:
        print(f'STOPPED: {e}')
    finally:
        signal.signal(signal.SIGINT, signal.SIG_IGN)  # a second Ctrl-C must not skip the restore
        if screen_on:
            try:
                off = test_screen(False)
                time.sleep(1)
                gone = not test_screen_focused()
                if not gone:
                    sh('am start --user 0 -a android.intent.action.MAIN -c android.intent.category.HOME')
                print(f"test screen disabled: {'yes' if off else 'NO'}; closed by the disable: "
                      f"{'yes' if gone else 'no (home started)'}")
            except Exception as e:  # keep going to the keyboard restore
                print(f'test screen cleanup failed: {type(e).__name__}')
        try:
            restore_state(base)
        except Exception as e:
            print(f'RESTORE FAILED: {type(e).__name__}; run `restore` again')
        try:
            save('handback', {'runs': runs, 'raw': raw, 'h4': h4})
        except Exception as e:
            print(f'could not save the raw runs: {type(e).__name__}')
    summary = summarize(runs)
    print(json.dumps(summary, indent=1))
    row, t, settle, why = suggest_row(runs)
    print(f'suggested row: {row} (T = {t} ms, SETTLE_MS {settle}): {why}')


# ---- self-checks (no phone) ----------------------------------------------------------------------

def selftest():
    n = 0

    def eq(got, want, what):
        nonlocal n
        n += 1
        if got != want:
            raise AssertionError(f'{what}: got {got!r}, want {want!r}')

    lan = LANTERN
    eq(norm('p/.Pseudo'), 'p/p.Pseudo', 'short id')
    eq(norm('null'), None, 'null')
    eq(enabled_ids('p/.Pseudo;123:v/.Voice:g/.G;1;2'), ['p/p.Pseudo', 'v/v.Voice', 'g/g.G'], 'enabled list')
    eq(enabled_ids(None), [], 'no list')
    eq(kind('g/.G', 'g/g.G'), 'original', 'original')
    eq(kind('dev.lantern.companion/dev.lantern.companion.LanternIme', 'g/.G'), 'Lantern', 'Lantern long form')
    eq(kind('p/.Pseudo', 'g/.G'), 'other', 'other')
    eq(kind(None, 'g/.G'), 'other', 'none is other')
    devs = 'List of devices attached\n20e9318\tdevice\nZD222LMDFV\tunauthorized\n\n'
    eq(device_refusal('20e9318', devs), None, 'listed device')
    eq('unauthorized' in device_refusal('ZD222LMDFV', devs), True, 'unauthorized refused')
    eq(device_refusal('no-such-serial', devs).startswith('no-such-serial is not listed'), True, 'absent refused')
    eq(parse_locked('User "Owner" (id=0, flags=0x13) (current): trusted=0, trustManaged=0, deviceLocked=0'),
       False, 'unlocked')
    eq(parse_locked('User "W" (id=10): deviceLocked=1\nUser "O" (id=0) (current): deviceLocked=1'), True, 'locked')
    eq(parse_locked(''), None, 'unread lock')
    eq(parse_wakefulness('  mWakefulness=Awake\n'), 'Awake', 'wakefulness')
    eq(live_session('{"phones":[{"serial":"ZD222LMDFV","state":"ready"}]}', 'ZD222LMDFV'), 'ready', 'live')
    eq(live_session('{"phones":[{"serial":"ZD222LMDFV","state":"paused"}]}', 'ZD222LMDFV'), None, 'paused')
    eq(live_session('{}', 'ZD222LMDFV'), None, 'no phones')
    O, L, X = 'original', 'Lantern', 'other'
    eq(classify([O, O]), 'clean', 'clean')
    eq(classify([L, L]), 'stuck', 'stuck')
    eq(classify([O, L, L]), 'returned', 'returned')
    eq(classify([L, O, O]), 'late', 'late')
    eq(h3_facts([(50, L), (150, O), (250, O)]), (True, O), 'h3 held')
    eq(h3_facts([(50, O), (150, L)]), (False, L), 'h3 back to Lantern')
    eq(h3_facts([(50, L), (150, L)]), (False, L), 'h3 never left')

    def run(case, reads, h3=None, selected=True, rc=0, n=1):
        return {'case': case, 'n': n, 'lantern_selected': selected, 'select_rc': rc,
                'reads': [(ms, ph, k) for ms, ph, k in reads], 'h3': h3}

    clean = run('H1', [(60, 'pre', O), (160, 'pre', O), (3100, 'post', O)])
    back = run('H1', [(60, 'pre', O), (340, 'pre', L), (3100, 'post', L)],
               h3={'held': True, 'end': O, 'reads': []})
    back2 = run('H2', [(60, 'pre', X), (870, 'pre', L), (3100, 'post', L)],
                h3={'held': True, 'end': O, 'reads': []})
    stuck = run('H1', [(60, 'pre', L), (160, 'pre', L), (3100, 'post', L)], h3={'held': True, 'end': O, 'reads': []})
    eq(run_facts(back)['back_ms'], 340, 'back ms')
    eq(run_facts(back)['first_lantern_ms'], 340, 'first ms')
    eq(suggest_row([clean, clean]), ('C', None, 500, 'not reproduced in any run'), 'row C')
    eq(suggest_row([clean, back, back2])[:3], ('A', 870, 1800), 'row A, T the largest')
    eq(suggest_row([back])[:3], ('A', 340, 700), 'row A, 2T rounded up')
    eq(settle_ms(100), 500, 'settle floor')
    eq(settle_ms(1500), 2000, 'settle cap')
    eq(suggest_row([stuck, clean])[:3], ('B', None, 500), 'row B')
    late = run('H1', [(60, 'pre', O), (2500, 'pre', L), (3100, 'post', L)], h3={'held': True, 'end': O, 'reads': []})
    eq(suggest_row([late])[0], 'D', 'row D: over 2000 ms')
    again = run('H1', [(60, 'pre', O), (3100, 'post', O), (3300, 'post', L)])
    eq(suggest_row([again])[0], 'D', 'row D: back after the list write')
    nothold = run('H1', [(60, 'pre', O), (340, 'pre', L), (3100, 'post', L)], h3={'held': False, 'end': L, 'reads': []})
    eq(suggest_row([nothold])[0], 'D', 'row D: second select did not hold')
    eq(suggest_row([run('H1', [], selected=False)])[0], 'not run', 'no selected run')
    s = summarize([clean, back, back2, stuck])
    eq((s['H1']['runs'], s['H1']['read_lantern_after_select'], s['H1']['first_ms_min'], s['H1']['first_ms_max']),
       (3, 2, 60, 340), 'summary H1')
    eq((s['H2']['h3_runs'], s['H2']['h3_held'], s['H2']['end_kinds']), (1, 1, {L: 1}), 'summary H2')
    eq(s['H1']['classes'], {'clean': 1, 'returned': 1, 'stuck': 1}, 'summary classes')
    dump = '\n'.join([
        'Input Method List:',
        '  InputMethod #0:',
        '    mId=p/.Pseudo mSettingsActivityName=p.Settings mIsVrOnly=false mSupportsSwitchingToNextInputMethod=false',
        '    mIsAuxiliary=true',
        '    Service:',
        '      ServiceInfo:',
        '        name=p.Pseudo',
        '        packageName=p',
        '  InputMethod #1:',
        '    mId=g/.G mSettingsActivityName=g.Settings mIsVrOnly=false mSupportsSwitchingToNextInputMethod=true',
        '    mIsAuxiliary=false',
        '    Service:',
        '      ServiceInfo:',
        '        name=g.G',
        '        packageName=g',
        '  InputMethod #2:',
        f'    mId={lan} mIsVrOnly=false',
        'Other section:',
        '  mId=x/.X',
    ])
    eq(sorted(parse_ime_dump(dump)), sorted(['p/p.Pseudo', 'g/g.G', norm(lan)]), 'dump entries')
    eq(h4_fields(dump, 'p/.Pseudo:v/.Voice:g/.G'),
       {'entry 2 of 3': ['(not in dumpsys)'],
        'entry 3 of 3': ['mIsAuxiliary', 'mSupportsSwitchingToNextInputMethod']}, 'H4 field names')
    rows = table_rows({'settings': {DEFAULT: 'g/.G', ENABLED: 'g/.G', HISTORY: None}, 'tmp': ['a']},
                      {'settings': {DEFAULT: 'g/.G', ENABLED: 'g/.G', HISTORY: 'g/.G;-1'}, 'tmp': ['a', 'b']})
    eq(rows, [(DEFAULT, 'same'), (ENABLED, 'same'), (HISTORY, 'changed'), ('/data/local/tmp', 'changed (+1 -0)')],
       'check table')
    line = run_line({**back, 'n': 2, 'test_screen_focused': True})
    eq(line, "H1 run 2/5: select exit 0, read Lantern's after the select: yes, first at 340 ms, reads returned, "
             "last read: Lantern, test screen focused: yes; H3 held, ended original", 'run line')
    printed = line + json.dumps(summarize([clean, back, back2, stuck])) + repr(suggest_row([back]))
    eq(any(x in printed for x in ('p/', 'g/', 'v/', 'dev.lantern')), False, 'printed output carries no id')
    print(f'selftest: {n} checks OK')


def main(argv):
    if len(argv) == 1 and argv[0] in ('-h', '--help'):
        print(__doc__)
        return 0
    if argv == ['selftest']:
        selftest()
        return 0
    if len(argv) != 2 or argv[1] not in ('baseline', 'handback', 'restore', 'check'):
        print('REFUSED: usage: s12_ime_restore.py <serial> baseline|handback|restore|check | selftest | --help')
        return 2
    serial, cmd = argv
    try:
        devices = subprocess.run([ADB, 'devices'], capture_output=True, text=True, timeout=15)
        why = device_refusal(serial, devices.stdout) if devices.returncode == 0 \
            else f'`adb devices` exit {devices.returncode}; {serial} not checked'
        if why:
            raise Refused(why)
        common.SERIAL = serial
        {'baseline': baseline, 'handback': handback, 'restore': restore, 'check': check}[cmd]()
    except Refused as e:
        print(f'REFUSED: {e}')
        return 2
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
