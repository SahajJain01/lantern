# Lantern Field Fixes (Plan 5) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Sahaj's standing instruction for execution:** device steps are DEFERRED to one acceptance run
> at the end (Task 6). Implementers still write and run every host test, the helper build and the
> suite's self-tests, and they write each task's `device_test.py` items and the key probe. They run
> no `build.py install`, no `device_test.py` and no `key_probe.py` against a phone, and they report
> each device step as DEFERRED, never as done.

**Goal:** lanternd finds `adb` even when it starts before the login PATH has `~/.local/bin`; a
journaled keyboard original never contains the Lantern keyboard, and no restore leaves it
enabled; the device suite waits for lanternd to settle after a restart before it reads a
baseline; Ctrl shortcuts get a device probe and Linux scan codes on injected keys; item 26 is
re-run.

**Architecture:**
- **adb lookup.** A new `adb_locate` module finds the adb binary on each spawn, first from
  `LANTERN_ADB`, then `PATH`, then fixed fallback paths. It caches the result while that file is
  still executable and logs the path it found (or the one "not found" error) once per change.
  `Adb::new` and `track_devices` use it. Tests keep passing an explicit program.
- **Keyboard journal.** `Change` gets an optional rule that cleans the original before it is
  journaled. The `enabled_input_methods` original loses the Lantern IME, and a
  `default_input_method` original that is the Lantern IME becomes the first other enabled
  keyboard. `Journal.restore` applies the same cleaning to journals older helpers wrote. It also
  takes the Lantern IME out of an enabled list that someone changed during the session. A small
  `KeyboardCheck` logs when the selected keyboard stops being Lantern's during a session (field
  finding 2). It only logs: no re-assert, no protocol change.
- **Suite settle.** `device_test.py` gains a pure `lanternd_settled(...)` predicate and a
  `settle(serial)` wait. `read_baseline` runs it before `serves()`, so a live-flag reconnect that is
  still pending after a restart is seen.
- **Ctrl keys.** `Input.Policy.scanCode(keycode)` maps Android keycodes to Linux evdev codes. A
  `KeyProbe` entry point in the helper jar, driven by `tools/key_probe.py`, types marker words and
  Ctrl+Backspace in several encodings into the focused field of a display. Sahaj's one readout of
  the remote Notepad tells which encoding Windows App accepts. The live injection path fills the
  scan code in its own task (Task 5), so the acceptance run can keep it or revert it on the
  probe's evidence.

**Tech Stack:** Rust (tokio, existing crates only), Java helper (host-JVM tests), Python 3
(`tools/device_test.py`, `tools/key_probe.py`, `unittest` self-tests). No companion change, no
protocol change.

**Spec:** `docs/HANDOFF.md` sections "Next" (item 1 and 2), "Plan 4c device acceptance" (Found
during acceptance) and "Field findings on the Motorola" (2 and 3); the phone-safety rules in
`docs/superpowers/specs/2026-11-07-lantern-design.md` §4 (journal before change, restore only
Lantern's value). Read `docs/protocol.md` ("Session journal" and keyboard parts) before Task 3.

**Out of scope:** re-asserting the Lantern keyboard mid-session; a desktop notification for a
missing adb; changing `deviceId` on injected keys (the probe measures it, a later plan may act);
every Known minor issue not listed below.

**Known minor issues folded in** (HANDOFF "Known minor issues", same files, cheap):
- adb noise on stdout before `forward tcp:0`'s port number fails the forward (Task 2,
  `adb.rs`).
- `adb devices` in undo-setup has no timeout (Task 2, `main.rs`).
- The `--forget` restore-throws branch is untested (Task 3, `Cleanup.java`).
- "A mid-session keyboard change under `LOCAL` could draw into the video": now logged when it
  happens (Task 3). It is still not prevented.
- Ordinary `Input.send` ignores `setDisplayId`'s result (Task 5, `Input.java`).
- Item 31 doesn't check that lanternd saw the phone `unplugged` before the replug (Task 1,
  `device_test.py`).

## Decisions made in this plan (Sahaj may override)

1. **adb lookup order:** `LANTERN_ADB`, then each absolute `PATH` entry, then
   `$ANDROID_HOME/platform-tools/adb`, `$ANDROID_SDK_ROOT/platform-tools/adb`,
   `~/.local/bin/adb`, `~/Android/Sdk/platform-tools/adb`,
   `/usr/lib/android-sdk/platform-tools/adb`, `/opt/android-sdk/platform-tools/adb`. The first
   regular executable file wins. Empty or relative `PATH` entries are skipped.
2. **`LANTERN_ADB` is authoritative.** When it is set but not executable, lanternd logs the error
   and uses nothing else. This is also how tests forbid any fallback.
3. **No unit or `build.py` change.** The fallback list covers this PC (`~/.local/bin/adb`). Other
   installs set `Environment=LANTERN_ADB=…` in a drop-in (README).
4. **Missing adb is logged, not notified:** one `error` line per missing stretch, naming
   `LANTERN_ADB` and the places searched, and one `info` line with the path whenever adb is found
   or its path changes. lanternd keeps retrying `track-devices` with the existing backoff.
5. **Cleaned originals.**
   - `enabled_input_methods`: every entry whose component is `dev.lantern.companion/.LanternIme`
     is removed. If nothing is left, the original is recorded as absent (`null`), so the restore
     deletes the key.
   - `default_input_method`: an original that is absent or equals the Lantern IME becomes the
     first component of the cleaned enabled list. If there is none, it stays as read.
6. **Restore never leaves the Lantern IME enabled.** When `enabled_input_methods` still holds
   Lantern's value, the cleaned original is written back. When it was changed during the session
   but still lists the Lantern IME, only that entry is removed and everything else he changed is
   kept.
7. **Field finding 2 is a probe, not a fix.** During a session, at most once per 10 s and only
   when an `ime` frame arrives, the helper reads `default_input_method` on its own thread. Once
   per distinct value it logs `keyboard: default_input_method is <id>, not the Lantern keyboard`,
   then `keyboard: the Lantern keyboard is selected again` when it comes back. These log lines
   have timestamps, so logcat around the change can be captured next time.
8. **The key probe ships in the helper jar** (`dev.lantern.helper.KeyProbe`, run with
   `app_process` like Cleanup). It needs the shell uid and never runs on its own.
9. **Scan codes:** every keycode `host/lantern/src/window/keymap.rs` can send gets its Linux evdev
   code (`KEY_*` in `linux/input-event-codes.h`). Any other keycode gets 0. `deviceId` stays
   `VIRTUAL_KEYBOARD`, and the unlock path (`DisplayKeys`) is unchanged.
10. **Keep-or-partially-revert rule for Task 5** (acceptance; amended by ledger ruling R11):
    - If the probe shows the `scan` (v1) variant works, Task 5 stays.
    - Otherwise only the scan-code argument is reverted before the merge: `keyEventArgs` index 5
      back to `0`, and its two tests (`keyEventArgsCarryTheScanCode`,
      `scanCodeDoesNotChangeKeycodeOrMeta`) removed. The fail-closed drop of unbound input and the
      scan-code table stay; the whole commit is never reverted.
    - Only `lantern-now` (v0) works: the partial revert alone. Only `input-cmd` (v3) or only
      `scan-dev0` (v2) works: the partial revert plus a HANDOFF "Next" item for that encoding.
      None works: the partial revert plus a "Next" probe idea (a real keyboard source).
11. **Suite settle:** a phone counts as settled when lanternd is not told to ignore it
    (`LANTERN_SERIAL`), is not starting it, and reports it `plugged` exactly when adb lists it as
    `device`. `settle` waits up to 45 s.
12. **New suite items:** 35 `adb_found_without_path`, 36 `poisoned_ime_original_heals`, 37
    `keyboard_change_is_logged`. All three are automatic on `SERIAL`.

## Global Constraints

- Phones: Xiaomi 11T Pro `20e9318` (swipe, Android 17), Motorola edge 50 pro `ZD222LMDFV` (PIN,
  Android 16, work profile user 10). No root.
- **Protocol stays v1, byte for byte.** No new message, no new field. `git diff --stat
  host/proto` is empty at the end.
- **Every adb call names its serial (`adb -s S`) and has a timeout.** `track-devices` and
  undo-setup's `adb devices` are the only serial-less calls.
- **Phone safety (spec §4):** every phone setting is journaled before it changes. A restore
  writes only while the setting still holds Lantern's value, with Decision 6 as the one exception:
  it removes only Lantern's own entry. An absent original is deleted, never written as `null`.
  Restore paths: clean end, helper death (Cleanup), USB yank, `--forget`/undo-setup.
- **Never log typed text, clipboard text or a PIN.** Keycodes typed by the key probe are its own
  fixed markers. Keyboard component ids may be logged.
- **Values:**
  - `LANTERN_ADB`, the fallback list (Decision 1).
  - Keyboard check at most every 10 s.
  - Suite settle 45 s.
  - Key probe pause 300 ms between combos.
  - Lantern IME id `dev.lantern.companion/.LanternIme`.
- **Host test isolation (binding, every task).** Every `lantern` process a test spawns past
  argument parsing gets:
  - scratch `XDG_DATA_HOME`/`XDG_CONFIG_HOME`/`XDG_STATE_HOME`/`XDG_CACHE_HOME`;
  - `DBUS_SESSION_BUS_ADDRESS` pointing at a dead socket;
  - stubbed `kbuildsycoca6`, `notify-send`, `kdialog` first on PATH, each writing a marker the
    test asserts;
  - **from Task 2 on, `LANTERN_ADB` set to the test's stub adb or to a missing scratch path**, so
    no test can ever resolve the real `~/.local/bin/adb` and reach his phones.

  Spawned daemons stop through drop guards. In-process tests never call
  `Dirs::from_env()`/`companion::state_dir()`. Python self-tests set `TMPDIR` and `HOME`-derived
  paths to scratch and never call `adb`, `systemctl`, `busctl` or `journalctl`.
- **Fingerprint check (every implementer, every fix round)**, with the real environment
  (`unset XDG_DATA_HOME XDG_CONFIG_HOME XDG_CACHE_HOME XDG_STATE_HOME`), before and after a full
  `cargo test --workspace --offline`:
  ```sh
  find ~/.local/share/applications ~/.local/share/lantern ~/.local/share/desktop-directories \
       ~/.config/menus ~/.config/lantern ~/.local/state/lantern -printf '%p %T@ %s\n' 2>/dev/null | sort > fp
  ls ~/.cache | grep ksycoca6 >> fp
  ```
  The two must be identical. Also `ps -eo pid,args | grep target/debug/lantern` must be empty, and
  `systemctl --user show-environment | grep LANTERN` must be empty. From Task 2 on, also check
  `adb devices` before and after: a test reaching the real adb starts its server and can show up
  there. The two lists must match and no `lantern-*` forward may appear in `adb forward --list`.

## Review Focus

1. **A test resolving the real adb.** `~/.local/bin/adb` is on the agent's PATH and is now also a
   fallback, so a spawned `lantern` without a stub could run `undo-setup` or a session on his
   phones. Expected: every spawn pins `LANTERN_ADB`. Pinned by Task 2
   `explicit_lantern_adb_is_authoritative` and the Step 4 grep over `CARGO_BIN_EXE_lantern`.
2. **He changed his keyboards during a session** (enabled Gboard voice, picked another default).
   Expected: the restore removes only the Lantern entry from his list and leaves his default as he
   chose it. Pinned by Task 3 `restoreStripsOnlyLanternFromAChangedList` and the existing
   "changed since … left as is" tests.
3. **A journal left by an older helper** (crashed session, or the Motorola's poisoned original)
   recovered by the new one, or restored by `--forget`. Expected: the cleaned original is
   restored, never the Lantern IME. Pinned by Task 3 `recoveredPoisonedJournalIsCleaned` and
   `restoreCleansAnOldPoisonedJournal`.
4. **The suite settling on a phone that is meant to stay idle** (off, waiting, unplugged or
   ignored by `LANTERN_SERIAL`). Expected: `settle` returns at once instead of waiting 45 s or
   failing. Pinned by Task 1 `test_settled_for_idle_phones`.
5. **Ordinary typing after scan codes are added** (Shift, AltGr text, Vietnamese commits, the PIN
   path). Expected: the same characters arrive, and the unlock path is untouched. Pinned by
   Task 5 `scanCodeDoesNotChangeKeycodeOrMeta` and the acceptance re-run of items 12, 13 and 21.

---

## File Structure

```
tools/device_test.py                         MODIFY  settle before baselines, item 31 grace check, items 35-37
tools/test_device_test.py                    MODIFY  settle self-tests
host/lantern/src/adb_locate.rs               NEW     find adb: LANTERN_ADB, PATH, fallbacks; cache; one log per change
host/lantern/src/adb_locate_tests.rs         NEW     unit tests (included from adb_locate.rs)
host/lantern/src/{lib,adb,main}.rs           MODIFY  module, Adb/track_devices use the locator, last numeric port line,
                                                     bounded `adb devices` in undo-setup
host/lantern/src/adb_tests.rs                MODIFY
host/lantern/tests/{cli,fake_adb}.rs         MODIFY  LANTERN_ADB in every spawn; locator tests
android/helper/src/dev/lantern/helper/{ImeSetup,Change,Session,Journal,Main}.java   MODIFY  cleaned originals, restore rule
android/helper/src/dev/lantern/helper/KeyboardCheck.java   NEW   finding 2 log probe
android/helper/test/dev/lantern/helper/{ImeSetupTest,SessionTest,JournalTest}.java  MODIFY
android/helper/test/dev/lantern/helper/{KeyboardCheckTest,CleanupTest}.java          NEW
android/helper/src/dev/lantern/helper/Input.java          MODIFY  Policy.scanCode table (Task 4); live path (Task 5)
android/helper/src/dev/lantern/helper/KeyProbe.java       NEW     probe entry point + pure Plan
android/helper/test/dev/lantern/helper/{InputTest,KeyProbeTest}.java   MODIFY/NEW
tools/key_probe.py, tools/test_key_probe.py               NEW     probe driver + self-tests
README.md, docs/HANDOFF.md, docs/protocol.md (journal cleaning note)    MODIFY (Task 6)
```

Test commands:
- Host: `cd host && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --workspace --offline`
- Lint: `cargo clippy --workspace --offline --all-targets -- -D warnings` and `cargo fmt --check`
- Helper (a fresh worktree needs both builds before `cargo test`):
  `source ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py all`
- Suite self-tests: `TMPDIR=$(mktemp -d) python3 -m unittest tools/test_device_test.py -v`
- Probe self-tests: `TMPDIR=$(mktemp -d) python3 -m unittest tools/test_key_probe.py -v`
- Suite syntax: `python3 -m py_compile tools/device_test.py && python3 tools/device_test.py --help`
- Install and device run (Task 6 only): `python3 tools/build.py install && python3 tools/device_test.py …`

---

### Task 1: Suite: settle after a restart before reading a baseline

**Files:**
- Modify: `tools/device_test.py` (`serves`/`read_baseline` area, item 31)
- Test: `tools/test_device_test.py`

**Interfaces (Produces):**
- `lanternd_settled(st: dict, serial: str, adb_state: str | None, configured: str | None) -> bool`
  (pure). Returns True when any of these holds:
  - `configured` is set and is not `serial` (lanternd ignores the phone);
  - `adb_state != "device"` and the phone's entry is not `starting`;
  - `adb_state == "device"`, the phone's entry exists with `plugged: true`, and its state is not
    `starting`.

  The phone's entry is its item in `st["phones"]`. A missing entry counts as "not yet listed".
- `settle(serial=None, timeout=45) -> dict`. When `systemctl --user is-active lanternd` is not
  `active` (an item stopped it on purpose), it returns `{}` at once. Otherwise it runs
  `wait_daemon(15)`, then polls
  `lanternd_settled(status(), serial, adb_state(serial), systemd_env().get("LANTERN_SERIAL"))`
  every 0.5 s. It returns the last status. A timeout is a `Fail` naming the phone's last entry
  (state, plugged): `lanternd did not settle on <serial> within 45 s: …`.
- `read_baseline(serial)` calls `settle(serial)` before `serves(serial)`. Nothing else changes in
  its contract.
- Item 31 `unplug_one_keeps_other`: after the phone is back on adb it checks
  `wait_journal(unplugged_pattern(SERIAL), since=<pull time>, timeout=5)`. If that is missing it
  raises `Fail("plugged back within the unplug grace; redo with the cable out >= 15 s")`.

- [ ] **Step 1: Failing self-tests**
  - `test_settled_waits_for_the_adb_list`: phone `device` on adb, `st` with no `phones` → False;
    entry `{"serial":S,"state":"unplugged","plugged":false}` → False; `plugged:true`,
    `state:"waiting"` → True.
  - `test_settled_waits_out_a_start`: `plugged:true,state:"starting"` → False; `ready`,
    `retrying` and `off` → True.
  - `test_settled_for_idle_phones`: `configured="OTHER"` → True with any `st`; adb state `None`
    with entry `unplugged` → True; `waiting` → True.
  - `test_settle_returns_when_lanternd_is_stopped`: with `systemctl` faked to report `inactive`,
    `settle("S")` returns `{}` without calling `status`.
  - `test_read_baseline_settles_before_serves`: with `settle`, `serves`, `systemctl` and
    `wait_phone` monkeypatched to record calls, `read_baseline("S")` calls `settle("S")` before
    `serves("S")`.
  - `test_item_31_checks_the_grace`: the source of `unplug_one_keeps_other` contains
    `unplugged_pattern(` (a source check, as `test_no_stdin_waits` does).
- [ ] **Step 2:** Run the suite self-tests. Expected: FAIL (missing names).
- [ ] **Step 3:** Implement the interfaces above.
- [ ] **Step 4:** Run the self-tests, then `python3 -m py_compile tools/device_test.py && python3
  tools/device_test.py --help`. Expected: PASS.
- [ ] **Step 5: Device check** (DEFERRED to Task 6): items 24 and 26 no longer fail
  "released" in setup right after a previous run's cleanup, and item 31 is re-run in Pass B.
- [ ] **Step 6:** Commit with `test(device): wait for lanternd to settle after a restart before reading a baseline; item 31 checks the unplug grace`.

### Task 2: Find adb independent of the boot PATH

**Files:**
- Create: `host/lantern/src/adb_locate.rs`, `host/lantern/src/adb_locate_tests.rs`
- Modify: `host/lantern/src/lib.rs`, `host/lantern/src/adb.rs`, `host/lantern/src/main.rs`,
  `host/lantern/src/daemon/mod.rs` (the `track_devices()` call only)
- Test: `adb_locate_tests.rs`, `adb_tests.rs`, `tests/fake_adb.rs`, `tests/cli.rs`
- Modify: `tools/device_test.py` (item 35)

**Interfaces (Produces):**
- `adb_locate`:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Source { Explicit, Path, Fallback }
  pub struct Env { pub explicit: Option<OsString>, pub path: Option<OsString>,
                   pub home: Option<PathBuf>, pub android_home: Option<OsString>,
                   pub sdk_root: Option<OsString> }
  impl Env { pub fn from_process() -> Self; }
  /// Decision 1's order; with `explicit` set, only that path (Decision 2).
  pub fn candidates(env: &Env) -> Vec<(PathBuf, Source)>;
  /// First candidate for which `usable` holds.
  pub fn resolve(env: &Env, usable: impl Fn(&Path) -> bool) -> Option<(PathBuf, Source)>;
  /// A regular file with an execute bit.
  pub fn is_executable(path: &Path) -> bool;
  pub struct Locator { /* Mutex<{ found: Option<PathBuf>, missing_logged: bool }> */ }
  impl Locator {
      pub fn new() -> Self;
      /// The cached path while still executable, else a fresh `resolve` with `env`. Logs `info`
      /// "adb found" (path, source) when the path changes, and `error` "adb not found …" once per
      /// missing stretch. Missing: returns `"adb"`, so the spawn error stays readable.
      pub fn program_with(&self, env: &Env) -> OsString;
  }
  /// Process-wide `Locator` (a `OnceLock`) with `Env::from_process()`.
  pub fn program() -> OsString;
  ```
  The error text is fixed: `adb not found; Lantern can't see phones. Install adb or set
  LANTERN_ADB=/path/to/adb (searched: <comma-separated candidates>)`. With `LANTERN_ADB` set it is
  `LANTERN_ADB=<value> is not an executable file`.
- `adb.rs`:
  - `Adb.program` becomes `Option<OsString>`. `Adb::new(serial)` stores `None`, and every spawn
    (`command()`, `remove_forward_blocking`) uses `adb_locate::program()`.
    `Adb::with_program` stores `Some`.
  - `track_devices()` becomes `track_devices_from(adb_locate::program)`.
    `pub fn track_devices_from(program: impl Fn() -> OsString + Send + 'static) -> impl Stream<…>`
    calls `program()` before every spawn, so a failed spawn re-resolves.
    `track_devices_with(p)` stays (it calls `track_devices_from` with a closure returning `p`).
  - `parse_forward_port(out)` returns the **last** line that parses as a `u16` in `1..=65535`
    (adb may print `* daemon started successfully` first).
  - `pub fn devices_text(limit: Duration) -> Result<String>` runs `<program()> devices`
    synchronously and kills it past `limit`. `devices_text_with(program, limit)` is its testable
    form.
- `main.rs` undo-setup uses `adb::devices_text(ADB_CALL_TIMEOUT)`.
- `tests/cli.rs`: the shared spawn setup sets `LANTERN_ADB` (to the test's stub adb, or to
  `<scratch>/no-adb`) on every `Command::new(env!("CARGO_BIN_EXE_lantern"))` that runs past
  argument parsing.

- [ ] **Step 1: Failing tests**
  - `adb_locate_tests.rs`:
    - `candidates_follow_the_order`: an `Env` with PATH `/a:/b`, home `/h`, android_home `/s`
      lists `/a/adb`, `/b/adb` (Path), then `/s/platform-tools/adb`, `/h/.local/bin/adb`,
      `/h/Android/Sdk/platform-tools/adb`, `/usr/lib/android-sdk/platform-tools/adb`,
      `/opt/android-sdk/platform-tools/adb` (Fallback), in that order.
    - `explicit_is_the_only_candidate`: explicit `/x/adb` gives exactly `[(/x/adb, Explicit)]`.
    - `empty_and_relative_path_entries_are_skipped`: PATH `:rel:/a` gives `/a/adb` only from
      PATH.
    - `home_local_bin_when_path_has_none`: `usable` true only for `/h/.local/bin/adb` resolves
      to it with `Fallback`.
    - `locator_reresolves_when_the_cached_file_goes`: a scratch executable is found, then
      deleted, and a second one placed in a later candidate dir is found on the next call.
    - `locator_logs_missing_once`: three calls with nothing usable log one `error` (use a
      `tracing` test subscriber writing to a buffer). A later call that finds adb logs one
      `info`.
    - `is_executable_rejects_dirs_and_plain_files`.
  - `adb_tests.rs` `parse_forward_port_takes_the_last_number`:
    `"* daemon not running; starting now at tcp:5037\n* daemon started successfully\n41234\n"`
    gives 41234; the existing cases still hold.
  - `tests/fake_adb.rs`:
    - `track_devices_reresolves_after_a_failed_spawn`: `track_devices_from` with a closure that
      returns a missing path on the first call and the fake adb after. The fake's `Online`
      arrives within 3 s.
    - `devices_text_times_out`: a fake adb that sleeps 30 s, with a 1 s limit, errs within 3 s
      and leaves no child behind (`try_wait`).
  - `tests/cli.rs`:
    - `daemon_finds_adb_in_home_local_bin_without_path`: scratch `HOME` holding
      `.local/bin/adb` (a stub writing a marker and answering `track-devices` with `0000`), PATH
      = the stubs dir without adb, `LANTERN_ADB` unset. The daemon writes the marker within
      5 s, and stderr has `adb found` with that path.
    - `explicit_lantern_adb_is_authoritative`: `LANTERN_ADB=<scratch>/no-adb`, and a stub adb
      with a marker first on PATH. The marker never appears within 3 s, and stderr has
      `LANTERN_ADB=<scratch>/no-adb is not an executable file` exactly once.
- [ ] **Step 2:** Run the host tests. Expected: FAIL.
- [ ] **Step 3:** Implement. Add `LANTERN_ADB` to every existing cli spawn as above.
- [ ] **Step 4:** Run the host tests, clippy and fmt. Expected: PASS. Then run `grep -n
  'CARGO_BIN_EXE_lantern' host/lantern/tests/*.rs`: every hit past argument parsing sets
  `LANTERN_ADB` (list the usage-error spawns that exit before any adb use in the report).
  Fingerprint and `adb devices` identical before and after.
- [ ] **Step 5: Device item** (DEFERRED to Task 6): **item 35 `adb_found_without_path`**
  (automatic, `SERIAL`):
  1. Precondition `check`s: `/usr/bin/adb` and `/bin/adb` don't exist and `~/.local/bin/adb`
     does. Otherwise `Fail("can't test: …")`.
  2. Take `t0`, then `with manager_env(set={"PATH": "/usr/bin:/bin"})`.
  3. `wait_ready(30)`.
  4. `wait_journal(r'adb found.*\.local/bin/adb', t0, 10)`.
  5. The journal since `t0` has no `failed to start adb track-devices`.

  `manager_env`'s exit puts PATH back exactly (or unsets it) and restarts. Then `wait_ready`.
- [ ] **Step 6:** Commit with `fix: find adb without the login PATH (LANTERN_ADB, PATH, ~/.local/bin, SDK dirs); last numeric line of forward tcp:0; bounded adb devices in undo-setup`.

### Task 3: The Lantern keyboard never becomes a restore target; a changed keyboard is logged

**Files:**
- Modify: `android/helper/src/dev/lantern/helper/ImeSetup.java`, `Change.java`, `Session.java`,
  `Journal.java`, `Main.java` (wiring only)
- Create: `android/helper/src/dev/lantern/helper/KeyboardCheck.java`
- Test: `ImeSetupTest.java`, `SessionTest.java`, `JournalTest.java`; create
  `KeyboardCheckTest.java`, `CleanupTest.java`
- Modify: `tools/device_test.py` (items 36, 37)

**Interfaces (Produces):**
- `ImeSetup`:
  - `static String withoutEnabled(String list, String id)`: the `:`-separated list minus every
    entry whose component (before `;`) is `id`, in order. Returns null when `list` is null or
    nothing is left.
  - `static String cleanImeOrig(String orig, String enabledList)`: returns `orig` unless it is
    null or `ID`. In that case it returns the component of the first entry of
    `withoutEnabled(enabledList, ID)`, or `orig` when there is none.
  - `changes()`:
    - the `enabled_input_methods` change gets `.withOrig((orig, s) -> withoutEnabled(orig, ID))`;
    - `Change.ime(ID)` gets `.withOrig((orig, s) -> cleanImeOrig(orig, s.get("secure",
      "enabled_input_methods")))`.
- `Change`:
  - `interface OrigRule { String clean(String orig, SettingsBackend s); }`;
  - `Change withOrig(OrigRule rule)` returns a copy carrying the rule;
  - `String cleanOrig(String orig, SettingsBackend s)` is identity when there is no rule.
- `Session.start`: the journaled `orig` is `c.cleanOrig(<orig as computed today>, s)`. It is
  computed in the first loop, before any change is applied, so the rules read pre-session values.
- `Journal`:
  - `static final String ENABLED_KEY = "enabled_input_methods"` (ns `secure`).
  - In `restore`, for that entry: if the current value equals `set`, write
    `withoutEnabled(orig, ImeSetup.ID)`, or delete when that is null. If it differs and contains
    the Lantern IME, write `withoutEnabled(current, ImeSetup.ID)` and log `journal: removed the
    Lantern keyboard from secure/enabled_input_methods (changed since the session started)`.
  - For the IME entry whose `orig` is `ImeSetup.ID`: select `cleanImeOrig(orig, <the journal's
    enabled entry orig, else the current enabled value>)`.
  - Every other entry is unchanged.
- `KeyboardCheck`:
  ```java
  final class KeyboardCheck {
      static final long MIN_INTERVAL_MS = 10_000;
      KeyboardCheck(Supplier<String> current, LongSupplier clock, Consumer<String> log, Executor exec);
      /** Called by the ime relay for each frame; reads at most every MIN_INTERVAL_MS, on exec. */
      void onIme();
  }
  ```
  - Logs `keyboard: default_input_method is <id>, not the Lantern keyboard` once per distinct
    non-Lantern value, and `keyboard: the Lantern keyboard is selected again` on the way back.
  - A read that throws is logged once as `keyboard: check failed: <class>` and counts as no
    change.
  - On the device: `current` is `() -> new ShellSettings().get("secure",
    "default_input_method")`; `exec` is a single daemon thread `lantern-kbd-check` with a queue of
    1 that discards when busy.
  - `ImeSetup.Relay` gains the constructor `Relay(Predicate<Msg> send, BooleanSupplier
    keyboardSelected, Runnable onIme, Consumer<String> log, Executor exec)`. `ime()` runs `onIme`
    after the `keyboardSelected` check passes, and the old constructors pass a no-op. `Main`
    passes `keyboardCheck::onIme`.

- [ ] **Step 1: Failing tests** (fake `SettingsBackend` as in `SessionTest`)
  - `ImeSetupTest`:
    - `withoutEnabledRemovesOnlyLantern`: `"a/.A:dev.lantern.companion/.LanternIme:b/.B;1"`
      gives `"a/.A:b/.B;1"`; `ID` alone gives null; null gives null; a list without it is
      unchanged.
    - `cleanImeOrigFallsBackToFirstOtherKeyboard`: `(ID, "x/.X:ID")` gives `"x/.X"`;
      `("g/.G", …)` gives `"g/.G"`; `(null, "y/.Y;3")` gives `"y/.Y"`; `(ID, ID)` gives `ID`.
  - `SessionTest`:
    - `poisonedOriginalsAreCleanedWhenJournaled`: settings `enabled = "l/.Latin:" + ID`,
      `default = ID`. After `start` with `ImeSetup.changes()`, the journal has enabled
      `orig "l/.Latin"`, `set "l/.Latin:" + ID`, and IME `orig "l/.Latin"`. After `close()`,
      enabled reads `"l/.Latin"` and the selected IME is `l/.Latin`.
    - `recoveredPoisonedJournalIsCleaned`: a stored v2 journal from an older helper with enabled
      `orig` containing `ID`, and settings still at its `set` values. The new session's journal
      has cleaned originals.
  - `JournalTest`:
    - `restoreCleansAnOldPoisonedJournal`: a journal with enabled `orig "l/.L:" + ID` and IME
      `orig ID`, settings at `set`. After `restore`, enabled is `"l/.L"` and `selectIme("l/.L")`
      was called.
    - `restoreStripsOnlyLanternFromAChangedList`: enabled `set "l/.L:" + ID`, now
      `"l/.L:g/.G:" + ID`. After `restore` it is `"l/.L:g/.G"` with the "removed the Lantern
      keyboard" log line.
    - `restoreLeavesAChangedListWithoutLanternAlone`: now `"l/.L:g/.G"` → unchanged, with the
      existing "left as is" line.
    - `restoreDeletesWhenOnlyLanternWasEnabled`: `orig ID`, now at `set` → the key is deleted.
  - `KeyboardCheckTest` (direct executor, fake clock):
    - `logsOncePerChangedValue`: `ID`, then `g/.G` three times past the interval, then `ID`.
      Exactly two lines, in order.
    - `readsAtMostEveryTenSeconds`: five `onIme` within 9 s give one read.
    - `failedReadIsNoChange`: a throwing supplier logs `check failed` once and never the changed
      line.
  - `CleanupTest.forgetKeepsFilesWhenRestoreThrows`: `Cleanup.forget` with a stored journal and a
    backend whose `put` throws. It throws, and the scratch dir's `lantern-helper-x.jar` and the
    journal still exist (folded minor).
- [ ] **Step 2:** Run `source ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py helper`.
  Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `python3 tools/build.py all` and the host tests. Expected: PASS, and
  `git diff --stat host/proto` is empty.
- [ ] **Step 5: Device items** (DEFERRED to Task 6), automatic on `SERIAL`:
  - **Item 36 `poisoned_ime_original_heals`:**
    1. `baseline()`, then `lantern disconnect SERIAL` and wait `restored` (20 s).
    2. `adb -s S shell ime enable dev.lantern.companion/.LanternIme`. Check that it is listed in
       `enabled_input_methods`.
    3. `lantern connect SERIAL`, `wait_ready(20)`.
    4. Read `adb -s S shell cat /data/local/tmp/lantern-session.json`. The `enabled_input_methods`
       `orig` has no `LanternIme`, and the `default_input_method` `orig` equals `baseline()["ime"]`.
    5. While live, run `settings put secure enabled_input_methods "<ID>:<baseline imes>"` (same
       entries, another order).
    6. `lantern disconnect SERIAL` and wait `restored`, so the `imes` equal the baseline (no
       Lantern entry).
    7. Cleanup, each step guarded: if `LanternIme` is still in the enabled list with no session,
       `ime disable` it (and say so in the log as a FAIL detail); then `lantern connect SERIAL`
       and `wait_ready`.
  - **Item 37 `keyboard_change_is_logged`:**
    1. Ready, then `t0 = phone_now()`.
    2. `adb -s S shell ime set <baseline ime>`.
    3. Enable TestActivity and open a `Window` on it with the debug steps `focus;text:k` (as item
       12 does).
    4. Within 15 s, `logcat_since(t0, ["lantern"])` has `keyboard: default_input_method is
       <baseline ime>, not the Lantern keyboard`.
    5. Cleanup, guarded, in this order: `ime set dev.lantern.companion/.LanternIme` (so the
       end-of-session restore applies), close the window, disable TestActivity, `wait_ready`.
- [ ] **Step 6:** Commit with `fix(helper): strip the Lantern keyboard from journaled originals and from any restored enabled list; log a keyboard changed mid-session`.

### Task 4: Ctrl-shortcut probe: scan-code table, KeyProbe and its driver

**Files:**
- Modify: `android/helper/src/dev/lantern/helper/Input.java` (`Policy.scanCode` only; the live
  path is Task 5)
- Create: `android/helper/src/dev/lantern/helper/KeyProbe.java`, `tools/key_probe.py`,
  `tools/test_key_probe.py`
- Test: `InputTest.java`; create `KeyProbeTest.java`

**Interfaces (Produces):**
- `Input.Policy.scanCode(int keycode) -> int`: the Linux evdev code (`KEY_*` in
  `/usr/include/linux/input-event-codes.h`) for every Android keycode
  `host/lantern/src/window/keymap.rs` emits (`android_keycode` and the `KEYCODE_BACK`/`ESCAPE`
  constants), else 0. Match Android `KEYCODE_X` to `KEY_X`:
  - `DEL`→`KEY_BACKSPACE`, `FORWARD_DEL`→`KEY_DELETE`;
  - `CTRL_LEFT`→`KEY_LEFTCTRL` and so on for each side;
  - `META_*`→`KEY_*META`, `MOVE_HOME`→`KEY_HOME`, `NUMPAD_*`→`KEY_KP*`, `BACK`→`KEY_BACK`.
- `KeyProbe` (run as `CLASSPATH=<helper jar> app_process / dev.lantern.helper.KeyProbe
  display=<N> [variants=0,1,2]`):
  - `static final class Key { final int action, keycode, meta, deviceId, scanCode; }`.
  - `static List<Key> plan(int variant)` (pure) gives:
    1. the marker ` v<k>`: SPACE, V and digit `k`, each down/up with meta 0, `deviceId -1`,
       scan 0 (today's encoding, which types in Windows App);
    2. then Ctrl+Backspace in the variant's encoding: `CTRL_LEFT` down (meta `0x3000`),
       `DEL` down and up (meta `0x3000`), `CTRL_LEFT` up (meta 0).

    The variants differ only in that combo:
    - 0 `lantern-now`: `deviceId -1`, scan 0;
    - 1 `scan`: `deviceId -1`, scan `Policy.scanCode`;
    - 2 `scan-dev0`: `deviceId 0`, scan `Policy.scanCode`.
  - `static List<Key> end()`: the marker ` end`.
  - `main` checks every event with `Policy.requireBound` (fail closed). It injects with
    `INJECT_INPUT_EVENT_MODE_WAIT_FOR_FINISH`, pauses 300 ms between combos, and prints
    `probe: variant <k> <name> sent` per variant and then `probe: done`. Exit 2 with
    `probe: not bound to display <N>` (no keycode) on a bind failure.
- `tools/key_probe.py [--serial S] [--display N] [--jar PATH] [--readout TEXT]`:
  - Without `--readout`:
    1. Find the display with `rdc_display(text, pkg="com.microsoft.rdc.androidx")` over
       `adb -s S shell dumpsys activity activities`, unless `--display` is given.
    2. Find the jar named after `lantern status`'s `helper` sha in `/data/local/tmp`, unless
       `--jar` is given.
    3. Print the operator's steps and the legend.
    4. Run the probe for variants 0–2.
    5. Run variant 3 `input-cmd` (Android's own `input` command as a reference): `adb -s S shell
       "input -d N keyevent KEYCODE_SPACE KEYCODE_V KEYCODE_3"`, then `adb -s S shell "input -d N
       keycombination KEYCODE_CTRL_LEFT KEYCODE_DEL"`.
    6. Run the end marker.
  - With `--readout TEXT`: print `verdict(TEXT)`, one line per variant, `works`/`fails`.
  - Pure functions:
    - `rdc_display(dumpsys_text, pkg) -> int | None`: the number of the first `Display #N`
      section (N ≠ 0) whose lines before the next `Display #` mention `pkg`.
    - `verdict(readout) -> dict[str, bool]`: variant `k` works iff `v<k>` is absent from the
      readout. Fail if ` end` is absent (the probe didn't finish or the field lost focus).

- [ ] **Step 1: Failing tests**
  - `InputTest.scanCodesMatchLinux`: A 29→30, C 31→46, V 50→47, Z 54→44, DEL 67→14, ENTER 66→28,
    TAB 61→15, SPACE 62→57, ESCAPE 111→1, FORWARD_DEL 112→111, CTRL_LEFT 113→29, CTRL_RIGHT
    114→97, SHIFT_LEFT 59→42, ALT_LEFT 57→56, META_LEFT 117→125, DPAD_UP 19→103, 0 7→11, 1 8→2,
    F1 131→59, BACK 4→158. An unknown 999 gives 0.
  - `InputTest.everyWindowKeycodeHasAScanCode`: for the list of keycodes keymap.rs emits (copy
    them into the test with a comment naming the file), every `scanCode` is non-zero.
  - `KeyProbeTest`:
    - `variantsDifferOnlyInTheCtrlCombo`: `plan(0)` and `plan(1)` have the same length and the
      same marker keys, and differ only in the combo's scan codes (29/14 vs 0). `plan(2)` equals
      `plan(1)` except `deviceId 0` on the combo.
    - `comboMetaIsCtrl`: the Ctrl down and both DEL events carry `0x3000`, and the Ctrl up carries
      0.
    - `markerTypesVk`: `plan(2)`'s marker keycodes are SPACE 62, V 50 and `KEYCODE_2` (9).
  - `tools/test_key_probe.py`:
    - `test_rdc_display_finds_the_work_app`: a fixture with `Display #0` (launcher), `Display
      #19` holding `com.microsoft.rdc.androidx` with `U=10`, and `Display #21` (Settings) gives
      19. No match gives None.
    - `test_verdict`: `"start v0 v3 end"` gives v0 and v3 fails, v1 and v2 works. A readout
      without `end` raises.
    - `test_no_stdin_reads`: the source has no `input(` call.
- [ ] **Step 2:** Run the helper build and the probe self-tests. Expected: FAIL.
- [ ] **Step 3:** Implement. `Input.inject` is not changed in this task.
- [ ] **Step 4:** Run `python3 tools/build.py all`, the host tests and both Python self-test
  files. Expected: PASS.
- [ ] **Step 5: Device probe** (DEFERRED to Task 6 Step 5): runs before Task 5's behaviour is
  judged.
- [ ] **Step 6:** Commit with `feat(probe): Ctrl-shortcut key probe (KeyProbe, tools/key_probe.py) and the keycode-to-evdev table`.

### Task 5: Injected keys carry Linux scan codes; ordinary input fails closed on routing

**Files:**
- Modify: `android/helper/src/dev/lantern/helper/Input.java` (`inject`, `send`)
- Test: `InputTest.java`

**Interfaces:**
- Consumes: `Input.Policy.scanCode(int)` (Task 4).
- Produces:
  - `Input.Policy.keyEventArgs(Proto.Key k) -> int[] {action, keycode, repeat, meta, deviceId,
    scanCode, flags, source}` (pure). It returns `{keyAction, keycode, repeat, meta,
    VIRTUAL_KEYBOARD (-1), scanCode(keycode), 0, SOURCE_KEYBOARD}`. `inject` builds its `KeyEvent`
    from it.
  - `Input.send` drops the event when `InputManager.setDisplayId` returns false. It logs
    `input: event not bound to display <N>; dropped` once per display until a send to that display
    succeeds. It never logs a keycode.
  - `Policy.boundOrDrop(boolean set) -> boolean` (pure), used by `send`.

- [ ] **Step 1: Failing tests**
  - `keyEventArgsCarryTheScanCode`: Ctrl down (113, meta `0x3000`) gives scan 29, `deviceId -1`,
    source `0x101`; A gives 30.
  - `scanCodeDoesNotChangeKeycodeOrMeta`: for each window keycode, the args' keycode, meta and
    repeat equal the input's.
  - `unboundOrdinaryEventIsDropped`: `boundOrDrop(false)` is false and `boundOrDrop(true)` is
    true.
- [ ] **Step 2:** Run the helper build. Expected: FAIL.
- [ ] **Step 3:** Implement. `DisplayKeys` (the PIN path) stays unchanged.
- [ ] **Step 4:** Run `python3 tools/build.py all` and the host tests. Expected: PASS.
- [ ] **Step 5: Device check** (DEFERRED to Task 6): Pass A items 12 and 13 (text and Ctrl+C
  in the test screen), item 21 (PIN path unchanged), and the Windows App hand check after the
  probe.
- [ ] **Step 6:** Commit with `fix(helper): injected keys carry Linux scan codes; ordinary input is dropped when it can't be bound to its display`.

### Task 6: Docs and device acceptance

**Files:**
- Modify: `README.md`, `docs/HANDOFF.md`, `docs/protocol.md`, `tools/device_test.py`
  (docstring item list 1–37)

- [ ] **Step 1: Docs.**
  - README: how lanternd finds adb (Decision 1), `LANTERN_ADB` and its drop-in example
    (`~/.config/systemd/user/lanternd.service.d/adb.conf` with
    `[Service]\nEnvironment=LANTERN_ADB=/path/to/adb`).
  - protocol.md, session-journal part: originals are cleaned of the Lantern IME, and the
    enabled-list restore rule (Decision 6).
  - HANDOFF:
    - Plan 5 status and decisions 1–12;
    - field findings 2 and 3 updated with the probe results;
    - remove the folded Known minor issues;
    - remove the poisoned-`orig` workaround wording where it is now fixed;
    - Next.
  - Also update the `lantern-development` skill lines about the poisoned original and the boot
    PATH (the controller does this, not a subagent).
- [ ] **Step 2: Before installing**, back up the launcher files, menu fragments, Lantern state
  and settings to scratch (`references/device-acceptance.md` §1). Record `systemctl --user
  is-enabled lanternd` (install re-enables it). Ask Sahaj first if `lantern status` shows windows
  he is using. Check both phones' `enabled_input_methods`: the Motorola may still hold the
  leftover. **Don't** clear it: Pass B's first session must heal it, so record it as evidence.
- [ ] **Step 3: Give Sahaj every step in one message before starting.** Verify everything from
  the lanternd journal and logcat, never from a chat answer. Run each manual command in the
  background through `tee` to a scratch log. The message:
  1. Keep the desktop unlocked and both phones plugged in. I install the new build; lanternd
     restarts.
  2. Pass A (automatic, ~15 min, nothing to do).
  3. Pass B (two phones): when "Unlock your edge 50 pro" appears, click Enter PIN… and type the
     PIN. For item 31, **only when I say**: pull the Xiaomi's cable, keep it out at least 15 s,
     then plug it back.
  4. The Ctrl probe (Motorola): open Windows App's remote desktop in its Lantern window, open an
     empty Notepad there, click into it, then **don't touch the keyboard** until I say done. Then
     send me the Notepad line exactly (or a screenshot).
  5. Then, in that remote Notepad, try Ctrl+A, Ctrl+C and Ctrl+V yourself and tell me which work.
  6. Unplug the Motorola for item 26. Click Connect on "Connect your Xiaomi 11T Pro" as soon as
     it shows, and leave the cable alone.
  7. At the end I tell you which phone is connected and that every setting is back.
- [ ] **Step 4: Pass A** (both phones attached, the preflight pins `LANTERN_SERIAL=20e9318`):
  `python3 tools/build.py install && python3 tools/device_test.py`.
  - Expected: every automatic item PASS: 1–7, 9–13, 15–20, 22, 23, 34, 35, 36, 37.
  - Item 35 shows `adb found … ~/.local/bin/adb` with PATH `/usr/bin:/bin`.
  - Record the summary line in HANDOFF.
- [ ] **Step 5: Pass B and the Motorola keyboard.**
  `python3 tools/device_test.py --pair --manual --only 28 29 30 31`.
  - Expected: 4/4 PASS with no `ime disable` by hand.
  - If the Motorola held the leftover in Step 2, its first session's journal on the phone shows
    a cleaned `orig`. After the run, its `enabled_input_methods` has no `LanternIme`.
  - Item 31 now also needs the cable out ≥ 15 s; ask for one pull per message.
- [ ] **Step 6: Ctrl probe** (Motorola served, Windows App window open, remote Notepad focused):
  `python3 tools/key_probe.py --serial ZD222LMDFV`, then `python3 tools/key_probe.py --readout
  "<his line>"`.
  - Apply Decision 10. If Task 5 is partially reverted, rebuild, reinstall and re-run Pass A items 12 and
    13.
  - Record the verdict and his Ctrl+A/C/V hand check in HANDOFF field finding 3.
- [ ] **Step 7: Item 26** (Motorola unplugged, Xiaomi only):
  `python3 tools/device_test.py --manual --only 26`.
  - Read `Connect clicked … open=` in the journal before calling any result a Lantern bug.
  - After two procedural misses, follow the skill's "stop retrying" rule.
- [ ] **Step 8: Restore and report.**
  - Put Start at login back as recorded.
  - `LANTERN_SERIAL` must be unset.
  - Check both phones' `phone_state`: stay-awake, keyboard and enabled list are their originals.
  - Tell Sahaj which phone is connected.
- [ ] **Step 9:** Commit with `docs: Plan 5 acceptance, adb lookup, keyboard journal rules and the Ctrl probe result`.
