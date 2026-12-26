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

Recovery manifest: the private baseline.json retains the exact DEFAULT, ENABLED and HISTORY settings,
plus the original /data/local/tmp listing; s12_current_<serial> points at that directory. Preserve both
until an authorized check is entirely `same`. SIGINT/SIGTERM request abort and bounded best-effort
cleanup; SIGKILL, power loss and host failure CANNOT run finally. Never automatically retry handback.
After fresh desk/resource/scope authorization and the shared-phone gate, inspect the private manifest,
ensure no Lantern session owns restoration, disable the test screen using the existing TEST_ACTIVITY
broadcast (enabled=false), then use `restore` and `check`. A failed/unknown readback remains HELD;
stop for the operator rather than guessing, retrying hardware work or recording an acceptance row.
S12 hardware phases and row application remain deferred; sealed host selftests are not S12 acceptance.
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
    """Validate observed phone facts; only an explicit valid collection can establish absence."""
    data = json.loads(status_json)
    if not isinstance(data, dict) or not isinstance(data.get('phones'), list):
        raise ValueError('status phone collection unavailable')
    seen, selected = set(), None
    known = (*LIVE_STATES, 'undoing', 'paused', 'unplugged', 'waiting', 'off')
    for phone in data['phones']:
        if not isinstance(phone, dict):
            raise ValueError('invalid phone record')
        name, state = phone.get('serial'), phone.get('state')
        if not isinstance(name, str) or not name or name in seen or state not in known:
            raise ValueError('phone identity or state unavailable')
        seen.add(name)
        if name == serial and state in (*LIVE_STATES, 'undoing'):
            selected = state
    return selected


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


def commands_ok(run):
    """Every experimental command needs an observed zero exit, including conditional H3."""
    codes = [run.get(key) for key in ('enable_rc', 'lantern_set_rc', 'select_rc', 'list_rc')]
    if run.get('h3') is not None:
        codes.append(run['h3'].get('select_rc'))
    return all(type(code) is int and code == 0 for code in codes)


def suggest_row(runs):
    """(row, T ms or None, SETTLE_MS or None, why) for the plan's evidence-gated table."""
    if any(not commands_ok(run) for run in runs):
        return 'held', None, None, 'experimental command failed or its status is unavailable'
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
        raw.append({'ms': ms, 'ms_since_lantern': round((t - t_lan) * 1000) if t_lan is not None else None, 'value': v})
        k += 1
    return reads, raw


def locked():
    return parse_locked(out('dumpsys trust'))


def test_screen_focused():
    """True/False only from a unique display-0 current window; other/unknown displays refuse."""
    rc, text = sh('dumpsys window displays')
    if rc:
        return None
    sections = re.split(r'(?m)^\s*Display: mDisplayId=(\d+)\b[^\n]*', text)
    phone = [sections[i + 1] for i in range(1, len(sections), 2) if sections[i] == '0']
    if len(phone) != 1:
        return None
    windows = re.findall(r'\bmCurrentFocus=Window\{([^}\n]+)\}', phone[0])
    if len(windows) != 1:
        return None
    components = re.findall(r'\b([\w.]+/[\w.]+)(?=\s|$)', windows[0])
    if len(components) != 1:
        return None
    return norm(components[0]) == norm(TEST_SCREEN)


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


def diagnostic(*args, **kwargs):
    """Best-effort output only: diagnostics must never abort remaining restoration."""
    try:
        print(*args, **kwargs)
        return True
    except Exception:
        return False


def restore_state(base, quiet=False):
    """Best-effort *all* baseline keys, then exact readback; any failed step holds the run.

    No initial read is required: a broken read must not skip restoration. Each write
    is bounded by sh(), and failure of one key never prevents another key's attempt.
    """
    want = base['settings']
    ok = True
    actions = ((ENABLED, lambda: put(ENABLED, want[ENABLED])),
               (DEFAULT, lambda: ime_set(want[DEFAULT])[0] if want[DEFAULT] else put(DEFAULT, None)),
               # ime set may canonicalize a short id: preserve the exact saved setting too.
               (DEFAULT, lambda: put(DEFAULT, want[DEFAULT])),
               (HISTORY, lambda: put(HISTORY, want[HISTORY])))
    for key, action in actions:
        try:
            if action() != 0:
                ok = False
                diagnostic(f'RESTORE WRITE FAILED: {key}')
        except Exception as e:
            ok = False
            diagnostic(f'RESTORE WRITE FAILED: {key} ({type(e).__name__})')
    try:
        time.sleep(VERIFY_S)
    except Exception as e:
        ok = False
        diagnostic(f'RESTORE WAIT FAILED: {type(e).__name__}')
    for key in KEYS:
        try:
            value = get(key)
            if value != want[key]:
                ok = False
                if key == DEFAULT:
                    diagnostic(f'DEFAULT NOT HELD: reads {kind(value, want[DEFAULT])}')
                else:
                    diagnostic(f'RESTORE NOT AS FOUND: {key}')
        except Exception as e:
            ok = False
            diagnostic(f'RESTORE READ FAILED: {key} ({type(e).__name__})')
    if ok and not quiet:
        ok = diagnostic('AS FOUND')
    return ok


def no_session():
    """Read-only probes with producer exit status intact; unknown never means absent."""
    rc, listing = sh('ls /data/local/tmp')
    if rc != 0:
        raise Refused('session journal observation unavailable')
    if 'lantern-session.json' in listing.split():
        raise Refused('a Lantern session journal is on the phone')
    rc, text = sh(HELPER_PGREP)
    if rc == 0 and text.strip():
        raise Refused("Lantern's helper runs on the phone")
    if rc != 1 or text.strip():
        raise Refused('helper observation unavailable')


def restore():
    _, base = baseline_data()
    no_session()
    return 0 if restore_state(base) else 1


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
    no_session()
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
    else:
        raise Refused(f'lantern status unavailable (exit {p.returncode})')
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
    if case == 'H2' and test_screen_focused() is not True:
        raise Stop('the test screen focus is lost or unknown')
    run = {'case': case, 'n': n}
    rc_en = sh(f'ime enable {shlex.quote(LANTERN)}')[0]
    rc_set = ime_set(LANTERN)[0]
    t_lan = time.monotonic()
    time.sleep(SELECTED_WAIT_S)
    before = get(DEFAULT)
    run['lantern_selected'] = kind(before, original) == 'Lantern'
    if case == 'H2':
        run['test_screen_focused'] = test_screen_focused()
        if run['test_screen_focused'] is not True:
            raise Stop('the test screen focus is lost or unknown')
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
    complete = False
    cleanup_ok = True
    cleaning = False
    previous = {s: signal.getsignal(s) for s in (signal.SIGINT, signal.SIGTERM)}

    def interrupted(signum, frame):
        if not cleaning:
            raise Stop('termination requested')

    try:
        # Install inside the protected region, before the first device write.
        for sig in previous:
            signal.signal(sig, interrupted)
        for n in range(1, RUNS + 1):
            runs.append(one_run('H1', n, base, raw))
            if not commands_ok(runs[-1]):
                raise Stop('experimental command failed')
            if not restore_state(base, quiet=True):
                raise Stop('the phone did not read as found after a run')
        if not test_screen(True):
            raise Stop('the test screen could not be enabled')
        rc, _ = sh(f'am start --user 0 --display 0 -n {TEST_SCREEN}')
        if rc != 0:
            raise Stop('display-0 test-screen launch failed')
        end = time.monotonic() + 5
        while test_screen_focused() is not True:
            if time.monotonic() > end:
                raise Stop(f'the test screen is not focused on display 0 (am start exit {rc})')
            time.sleep(0.3)
        for n in range(1, RUNS + 1):
            runs.append(one_run('H2', n, base, raw))
            if not commands_ok(runs[-1]):
                raise Stop('experimental command failed')
            if not restore_state(base, quiet=True):
                raise Stop('the phone did not read as found after a run')
        complete = True
    except (Stop, Exception, KeyboardInterrupt) as e:
        # Exceptions may contain keyboard ids or raw shell output.
        cleanup_ok = diagnostic(f'STOPPED: {type(e).__name__}') and cleanup_ok
    finally:
        cleaning = True
        # Repeated INT/TERM must not interrupt another baseline key's restore.
        # SIGKILL/power loss cannot run finally; baseline.json is the recovery manifest.
        try:
            for sig in previous:
                signal.signal(sig, signal.SIG_IGN)
            try:
                off = test_screen(False)  # attempt even if an H1 failure preceded screen enable
                time.sleep(1)
                gone = test_screen_focused() is False
                cleanup_ok = off and gone and cleanup_ok
                cleanup_ok = diagnostic(f"test screen disabled: {'yes' if off else 'NO'}; closed: "
                                        f"{'yes' if gone else 'unknown/no'}") and cleanup_ok
            except Exception as e:
                cleanup_ok = False
                diagnostic(f'test screen cleanup failed: {type(e).__name__}')
            try:
                cleanup_ok = restore_state(base) and cleanup_ok
            except Exception as e:
                cleanup_ok = False
                diagnostic(f'RESTORE FAILED: {type(e).__name__}')
            try:
                save('handback', {'runs': runs, 'raw': raw, 'h4': h4,
                                  'complete': complete, 'cleanup_ok': cleanup_ok})
            except Exception as e:
                cleanup_ok = False
                diagnostic(f'could not save the raw runs: {type(e).__name__}')
        finally:
            for sig, handler in previous.items():
                signal.signal(sig, handler)
    if not complete or not cleanup_ok:
        diagnostic('HELD: incomplete run or cleanup failure; no acceptance row. Keep private baseline for authorized recovery.')
        return 1
    summary = summarize(runs)
    if not diagnostic(json.dumps(summary, indent=1)):
        return 1
    row, t, settle, why = suggest_row(runs)
    return 0 if diagnostic(f'suggested row: {row} (T = {t} ms, SETTLE_MS {settle}): {why}') else 1


# ---- self-checks (no phone) ----------------------------------------------------------------------

def _selftest_world(*, fault=None, fail_key=None, screen_failure=False, read_failure=False):
    """Test-only fake device edges; the orchestration and restores stay real."""
    from contextlib import contextmanager, ExitStack, redirect_stdout, redirect_stderr
    from io import StringIO
    from types import SimpleNamespace
    from unittest.mock import patch

    @contextmanager
    def world():
        original = 'fixture.keyboard/.Original'
        base = {'settings': {DEFAULT: original, ENABLED: original + ';17',
                             HISTORY: original + ';17'}, 'tmp': []}
        w = SimpleNamespace(base=base, values=dict(base['settings']), writes=[], calls=[],
                            stdout=StringIO(), stderr=StringIO(), now=0., enabled_runs=0,
                            screen=False, lock=False, power='Awake', journal='no', helper='',
                            fault_fired=False, fault_boundary=None, focus='auto', status_json='{"phones":[]}', status_rc=0,
                            write_rc=0, read_override=None, cleanup_signals=[], saved=[],
                            journal_rc=0, helper_rc=1, launch_rc=0, focus_display='0',
                            experiment=None, experiment_phase=1, experiment_fired=False,
                            original_selects=0, output_failure=None, output_broken=False,
                            output_attempts=[])

        class Output(StringIO):
            def write(self, text):
                if w.output_broken:
                    w.output_attempts.append(text)
                    raise BrokenPipeError('fixture output unavailable')
                return super().write(text)

        w.stdout = Output()

        def get_fake(key):
            if read_failure:
                raise RuntimeError(original)
            return w.values[key] if w.read_override is None else w.read_override

        def put_fake(key, value):
            w.writes.append(('put', key, value))
            if key == fail_key and (fault is None or w.fault_fired):
                if w.output_failure == 'key':
                    w.output_broken = True
                raise RuntimeError(original)
            if key == ENABLED and w.experiment == 'list' and not w.experiment_fired \
                    and w.enabled_runs == w.experiment_phase:
                w.experiment_fired = True
                return 9
            w.values[key] = value
            return w.write_rc

        def select_fake(value):
            w.writes.append(('select', DEFAULT, value))
            if fail_key == DEFAULT:
                raise RuntimeError(original)
            if w.enabled_runs == w.experiment_phase and not w.experiment_fired:
                if value != LANTERN:
                    w.original_selects += 1
                stage = 'lantern-select' if value == LANTERN else 'target-select'
                if w.experiment == stage or (w.experiment == 'h3-select' and w.original_selects == 2):
                    w.experiment_fired = True
                    return 9, 'fixture command failed'
                if w.experiment == 'h3-select' and value != LANTERN:
                    w.values[DEFAULT] = LANTERN
                    return 0, ''
            w.values[DEFAULT] = value
            return 0, ''

        def shell_fake(cmd, timeout=30):
            w.calls.append(cmd)
            if cmd == 'ls /data/local/tmp':
                return w.journal_rc, 'lantern-session.json' if w.journal == 'yes' else ''
            if cmd == HELPER_PGREP:
                return w.helper_rc, w.helper
            if cmd.startswith('dumpsys window'):
                if w.focus is None:
                    return 0, ''
                focused = w.screen if w.focus == 'auto' else w.focus
                component = TEST_SCREEN if focused else 'fixture.other/.Main'
                header = '' if w.focus_display is None else f'Display: mDisplayId={w.focus_display}\n'
                return 0, header + f'  mCurrentFocus=Window{{a u0 {component}}}'
            if cmd.startswith('am start --user 0 --display 0 '):
                return w.launch_rc, ''
            if cmd.startswith('ime enable '):
                w.writes.append(('enable', ENABLED, LANTERN))
                w.values[ENABLED] += ':' + LANTERN
                w.enabled_runs += 1
                phase = 'H1' if w.enabled_runs == 1 else 'H2'
                if fault and fault.startswith(phase + '-'):
                    w.fault_fired = True
                    w.fault_boundary = len(w.writes)
                if fault == phase + '-runtime':
                    raise RuntimeError(original)
                if fault == phase + '-stop':
                    raise Stop(original)
                if fault in (phase + '-SIGINT', phase + '-SIGTERM'):
                    sig = getattr(signal, fault.split('-')[-1])
                    handler = signal.getsignal(sig)
                    if not callable(handler):
                        raise AssertionError('termination handler missing')
                    handler(sig, None)  # No OS signal or subprocess is sent.
                if w.experiment == 'enable' and not w.experiment_fired \
                        and w.enabled_runs == w.experiment_phase:
                    w.experiment_fired = True
                    return 9, ''
            return 0, ''

        def output_fake(cmd, timeout=30):
            if cmd == 'dumpsys power':
                return 'mWakefulness=' + w.power
            if cmd.startswith('test -e '):
                return w.journal
            if cmd.startswith('pgrep '):
                return w.helper
            if cmd.startswith('pm path '):
                return 'package:/fixture/companion.apk'
            if cmd == 'ime list -a -s':
                return LANTERN
            raise AssertionError('unexpected fake read')

        def screen_fake(on):
            w.writes.append(('screen', on))
            w.screen = on
            if not on:
                w.cleanup_signals.append(tuple(signal.getsignal(s) for s in (signal.SIGINT, signal.SIGTERM)))
                if w.output_failure == 'screen':
                    w.output_broken = True
            if not on and screen_failure:
                raise RuntimeError(original)
            return True

        def sleep_fake(seconds):
            w.now += seconds

        dump_file = SimpleNamespace(read_text=lambda: '{"text":""}')
        directory = SimpleNamespace(glob=lambda pattern: iter([dump_file]))
        replacements = dict(baseline_data=lambda: (directory, base), sh=shell_fake,
                            out=output_fake, get=get_fake, put=put_fake, ime_set=select_fake,
                            locked=lambda: w.lock, test_screen=screen_fake,
                            save=lambda name, value: w.saved.append((name, value)), RUNS=1)
        with ExitStack() as stack:
            for name, value in replacements.items():
                stack.enter_context(patch.object(sys.modules[__name__], name, value))
            def status_fake(argv, **kwargs):
                if argv != ['/sealed/lantern', 'status']:
                    raise AssertionError('unexpected subprocess door')
                return SimpleNamespace(returncode=w.status_rc, stdout=w.status_json, stderr='')
            stack.enter_context(patch.object(shutil, 'which', lambda name: '/sealed/lantern'))
            stack.enter_context(patch.object(subprocess, 'run', status_fake))
            stack.enter_context(patch.object(time, 'sleep', sleep_fake))
            stack.enter_context(patch.object(time, 'monotonic', lambda: w.now))
            stack.enter_context(redirect_stdout(w.stdout))
            stack.enter_context(redirect_stderr(w.stderr))
            yield w
    return world()


def selftest_no_io(eq):
    """A selftest dispatch must return before any serial/subprocess door."""
    from unittest.mock import patch
    with patch.object(sys.modules[__name__], 'selftest') as run_tests, \
            patch.object(subprocess, 'run', side_effect=AssertionError('subprocess forbidden')) as run, \
            patch.object(subprocess, 'Popen', side_effect=AssertionError('exec forbidden')) as popen:
        eq(main(['selftest']), 0, 'selftest dispatch status')
        eq(run_tests.call_count, 1, 'selftest dispatched without serial phase')
        eq((run.call_count, popen.call_count), (0, 0), 'selftest dispatch makes zero subprocess calls')


def selftest_refusal_no_write(eq):
    from unittest.mock import patch
    for rc, text, want in ((1, '', None), (0, '', None),
                           (0, 'mCurrentFocus=null\nmFocusedApp=TestActivity', None),
                           (0, 'Display: mDisplayId=0\n  mCurrentFocus=Window{a u0 fixture.other/.Main}', False),
                           (0, f'Display: mDisplayId=0\n  mCurrentFocus=Window{{a u0 {TEST_SCREEN}}}', True)):
        with patch.object(sys.modules[__name__], 'sh', lambda *args: (rc, text)):
            eq(test_screen_focused(), want, 'focus read is explicit and fail closed')
    for field, value in (('lock', True), ('lock', None), ('power', 'Asleep'),
                         ('power', 'unknown'), ('journal', 'yes'), ('helper', 'running')):
        with _selftest_world() as w:
            setattr(w, field, value)
            refused = False
            try:
                handback()
            except Refused:
                refused = True
            eq(w.writes, [], 'guard refusal leaves writes empty')
            eq(refused, True, 'unsafe or unknown state refused')
    for status_json, status_rc in (('not-json', 0), ('{}', 1), *(
            (json.dumps({'phones': [{'serial': common.SERIAL, 'state': state}]}), 0)
            for state in LIVE_STATES)):
        with _selftest_world() as w:
            w.status_json, w.status_rc = status_json, status_rc
            refused = False
            try:
                handback()
            except Refused:
                refused = True
            eq(w.writes, [], 'live or unavailable status leaves writes empty')
            eq(refused, True, 'live or unavailable status refused')
    for focus in (None, False):
        with _selftest_world() as w:
            w.focus = focus
            refused = False
            try:
                one_run('H2', 1, w.base, [])
            except Stop:
                refused = True
            eq(w.writes, [], 'unknown or lost H2 focus refuses before IME writes')
            eq(refused, True, 'unknown or lost H2 focus refused')


def selftest_cleanup_failure_paths(eq):
    for phase in ('H1', 'H2'):
        for failure in ('runtime', 'stop', 'SIGINT', 'SIGTERM'):
            with _selftest_world(fault=phase + '-' + failure, fail_key=ENABLED,
                                 screen_failure=True) as w:
                previous = {s: signal.getsignal(s) for s in (signal.SIGINT, signal.SIGTERM)}
                try:
                    status = handback()
                except (Exception, KeyboardInterrupt):
                    status = None
                eq(w.fault_fired, True, 'requested H1/H2 failure path actually reached')
                eq(('screen', False) in w.writes, True, 'screen disable attempted on every abort')
                eq(w.cleanup_signals, [(signal.SIG_IGN, signal.SIG_IGN)],
                   'repeated INT and TERM ignored throughout cleanup')
                for key in KEYS:
                    eq(any(call[0] in ('put', 'select') and call[1] == key for call in w.writes),
                       True, 'all baseline restores attempted despite earlier failure')
                    eq(('put', key, w.base['settings'][key]) in w.writes[w.fault_boundary:],
                       True, 'post-fault suffix attempts exact baseline key restore')
                eq(('screen', False) in w.writes[w.fault_boundary:], True,
                   'post-fault suffix disables screen')
                eq(status, 1, 'abort or cleanup failure is non-success')
                eq('suggested row:' in w.stdout.getvalue(), False, 'failed cleanup cannot suggest row')
                eq({s: signal.getsignal(s) for s in previous}, previous, 'signal dispositions restored')
    for key in (*KEYS, None):
        with _selftest_world(fail_key=key, read_failure=key is None) as w:
            w.values = {DEFAULT: LANTERN, ENABLED: LANTERN, HISTORY: 'fixture.other/.Other'}
            eq(restore_state(w.base), False, 'restore write or readback failure is non-success')
            for baseline_key in KEYS:
                eq(any(c[0] in ('put', 'select') and c[1] == baseline_key for c in w.writes),
                   True, 'restore attempts every baseline key even when reads fail')
    for override in ('nonzero', 'mismatch'):
        with _selftest_world() as w:
            if override == 'nonzero':
                w.write_rc = 9  # Even matching readback cannot erase a failed write.
            else:
                w.read_override = LANTERN
            eq(restore_state(w.base), False, 'nonzero write or mismatched readback holds restore')
            eq('AS FOUND' in w.stdout.getvalue().splitlines(), False, 'failed restore never prints success')
    with _selftest_world(screen_failure=True) as w:
        eq(handback(), 1, 'completed measurements with failed screen cleanup are non-success')
        eq(w.enabled_runs, 2, 'screen-only cleanup failure follows both H1 and H2')
        eq('suggested row:' in w.stdout.getvalue(), False, 'screen-only failure cannot suggest row')
    with _selftest_world() as w:
        from unittest.mock import patch
        screen = test_screen

        def fail_final_read(on):
            result = screen(on)
            if not on:
                w.read_override = LANTERN
            return result

        with patch.object(sys.modules[__name__], 'test_screen', fail_final_read):
            eq(handback(), 1, 'final restore readback failure is non-success')
        eq(w.enabled_runs, 2, 'final readback failure follows completed measurements')
        eq('suggested row:' in w.stdout.getvalue(), False, 'final readback failure cannot suggest row')
    with _selftest_world() as w:
        eq(handback(), 0, 'complete clean handback succeeds')
        eq(w.values, w.base['settings'], 'clean handback restores exact baseline')
        eq('suggested row:' in w.stdout.getvalue(), True, 'clean completed run can suggest row')
        first = w.saved[0][1]['raw'][0]['pre'][0]
        eq((first['ms'], first['ms_since_lantern']), (0, 2000),
           'private samples retain target-select and initial Lantern-select clocks')


def selftest_no_private_output(eq):
    for fault in (None, 'H1-stop', 'H2-runtime', 'H2-SIGTERM'):
        with _selftest_world(fault=fault) as w:
            try:
                handback()
            except (Exception, KeyboardInterrupt):
                pass
            text = w.stdout.getvalue() + w.stderr.getvalue()
            eq(any(value in text for value in ('fixture.keyboard', 'fixture.other', LANTERN)),
               False, 'captured output excludes raw fixture keyboard ids')


def selftest_fix1_status(eq):
    """SPEC01: missing/error observations cannot authorize a write."""
    malformed = ({}, {'phones': None}, {'phones': {}}, {'phones': [None]},
                 {'phones': [{'serial': common.SERIAL}]},
                 {'phones': [{'serial': common.SERIAL, 'state': 'unknown'}]})
    for value in malformed:
        with _selftest_world() as w:
            w.status_json = json.dumps(value)
            refused = False
            try:
                handback()
            except Refused:
                refused = True
            eq(w.writes, [], 'malformed status never authorizes a write')
            eq(refused, True, 'malformed status is explicitly refused')
    for field, rc in (('journal_rc', 2), ('journal_rc', 1), ('helper_rc', 2), ('helper_rc', 127)):
        with _selftest_world() as w:
            setattr(w, field, rc)
            refused = False
            try:
                handback()
            except Refused:
                refused = True
            eq(w.writes, [], 'failed session probe never authorizes a write')
            eq(refused, True, 'failed session probe explicitly refused')
    for state in ('paused', 'unplugged', 'waiting', 'off'):
        with _selftest_world() as w:
            w.status_json = json.dumps({'phones': [{'serial': common.SERIAL, 'state': state}]})
            eq(handback(), 0, 'supported observed nonlive state is preserved')


def selftest_fix1_commands(eq):
    """SPEC02: failed experimental commands are held, including row-B select status."""
    stuck = {'case': 'H1', 'n': 1, 'lantern_selected': True, 'select_rc': 9,
             'enable_rc': 0, 'lantern_set_rc': 0, 'list_rc': 0,
             'reads': [(0, 'pre', 'Lantern'), (3100, 'post', 'Lantern')]}
    eq(suggest_row([stuck])[0], 'held', 'row B requires target select exit zero')
    eq(suggest_row([{**stuck, 'select_rc': 0}])[0], 'B', 'successful stuck target select qualifies B')
    for phase in (1, 2):
        for command in ('list', 'target-select', 'enable', 'lantern-select', 'h3-select'):
            with _selftest_world() as w:
                w.experiment, w.experiment_phase = command, phase
                status = handback()
                eq(w.experiment_fired, True, 'requested experimental command failure actually reached')
                eq(status, 1, 'experimental failure cannot be repaired into success')
                eq(w.values, w.base['settings'], 'experimental failure still restores exact baseline')
                eq('suggested row:' in w.stdout.getvalue(), False, 'experimental failure has no row')


def selftest_fix1_focus(eq):
    """SPEC03: successful display0 launch AND positive display0 focus are required."""
    from unittest.mock import patch
    for display, want in (('0', True), ('7', None), (None, None)):
        header = '' if display is None else f'Display: mDisplayId={display}\n'
        text = header + f'  mCurrentFocus=Window{{a u0 {TEST_SCREEN}}}'
        with patch.object(sys.modules[__name__], 'sh', lambda *args: (0, text)):
            eq(test_screen_focused(), want, 'focus must be positively scoped to display zero')
    for launch_rc, display in ((9, '0'), (0, '7'), (0, None)):
        with _selftest_world() as w:
            w.launch_rc, w.focus_display = launch_rc, display
            status = handback()
            eq(w.enabled_runs, 1, 'failed launch or unknown/wrong display prevents H2 IME writes')
            eq(status, 1, 'unverified display zero is non-success')
            eq(('screen', False) in w.writes, True, 'failed H2 setup still disables test screen')
            eq(w.values, w.base['settings'], 'failed H2 setup restores baseline')
            eq('suggested row:' in w.stdout.getvalue(), False, 'unverified display zero has no row')


def selftest_fix1_output(eq):
    """Q2: broken diagnostics cannot prevent any remaining cleanup step."""
    for mode in ('screen', 'key'):
        with _selftest_world(fault='H2-runtime', fail_key=ENABLED if mode == 'key' else None) as w:
            w.output_failure = mode
            previous = {s: signal.getsignal(s) for s in (signal.SIGINT, signal.SIGTERM)}
            try:
                status = handback()
            except Exception:
                status = 'raised'
            eq(w.fault_fired, True, 'broken-output case reached H2 fault')
            for key in KEYS:
                eq(('put', key, w.base['settings'][key]) in w.writes[w.fault_boundary:], True,
                   'broken diagnostics cannot skip post-H2 baseline keys')
            eq(status, 1, 'broken diagnostic produces held status, not exception/success')
            eq({s: signal.getsignal(s) for s in previous}, previous, 'broken diagnostic restores dispositions')
            eq('suggested row:' in w.stdout.getvalue() + ''.join(w.output_attempts), False,
               'broken diagnostic never attempts a row')
    with _selftest_world(fail_key=ENABLED) as w:
        w.output_failure = 'key'
        try:
            ok = restore_state(w.base)
        except Exception:
            ok = 'raised'
        for key in KEYS:
            eq(('put', key, w.base['settings'][key]) in w.writes, True,
               'first-key diagnostic failure cannot skip remaining keys')
        eq(ok, False, 'broken restore diagnostic returns failure')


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
    eq(live_session('{"phones":[]}', 'ZD222LMDFV'), None, 'explicit no phones')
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
                'enable_rc': 0, 'lantern_set_rc': 0, 'list_rc': 0,
                'reads': [(ms, ph, k) for ms, ph, k in reads],
                'h3': {**h3, 'select_rc': 0} if h3 else None}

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
    for group in (selftest_no_io, selftest_refusal_no_write,
                  selftest_cleanup_failure_paths, selftest_no_private_output,
                  selftest_fix1_status, selftest_fix1_commands,
                  selftest_fix1_focus, selftest_fix1_output):
        group(eq)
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
        status = {'baseline': baseline, 'handback': handback, 'restore': restore, 'check': check}[cmd]()
        return 0 if status is None else status
    except Refused as e:
        print(f'REFUSED: {e}')
        return 2
    except (Exception, KeyboardInterrupt) as e:
        print(f'HELD: {type(e).__name__}; no acceptance row')
        return 1


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
