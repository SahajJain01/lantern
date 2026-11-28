# Lantern Restart and Restore Fixes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Standing instruction for execution:** device steps are DEFERRED to one acceptance run with
> Sahaj at the end (Task 6's run sheet), except Task 4, which is the phone spike and runs as soon
> as the Motorola is free, unlocked and he is at the desk. Implementers of every other task write
> and run every host test, the helper build (needed before `cargo test` in a fresh worktree) and
> the tools' self-tests. They run no `build.py install`, no `device_test.py`, no `adb` (the one
> exception is the fingerprint check's read-only `adb devices`), no `systemd-run` and no
> `systemctl` against lanternd, and nothing against a phone, the real lanternd or the real
> session bus. They report each device step as DEFERRED, never as done.

> **adb rule for everyone (binding, every task and the run sheet):** nobody runs `adb
> kill-server`, `adb start-server` or `adb reconnect`, reboots or replugs a phone, or restarts
> lanternd twice within 60 s, except where the run sheet's step D5 says so with Sahaj's word.
> Until this plan is installed, a lanternd stop can end the adb server, and quick restarts have
> wedged the Motorola's USB link once (28 Nov).

**Goal:** A lanternd stop or restart leaves the adb server running; ending a session never
leaves Lantern's keyboard selected on the phone; the device suite's self-tests give the same
result whatever `LANTERN_*` variables the caller's shell holds; and a run that owes a
permission revoke says so until it is paid.

**Architecture:**
- **lanternd (adb):** when lanternd is the main process of its systemd unit it starts a missing
  adb server through `systemd-run --user --scope`, so the server lives in a unit of its own, and
  gives each adb client it runs a server address (`tcp:127.0.0.1:<port>`) with which adb never
  starts a server by itself. Run by hand or by a test, lanternd behaves exactly as before.
- **Helper (keyboard):** `Journal.restore` ends with a check: if the phone's selected keyboard
  is Lantern's after the restore, it selects again, falls back through the other enabled
  keyboards, and as a last resort leaves none selected (the setting removed, never `ime
  reset`). It returns normally only when Lantern's keyboard is not the selected one.
- **Tools:** `test_device_test.py` takes the tool's `LANTERN_*` variables out of its process for
  the whole module; `two_phones` refuses the same phone twice; the suite's last lines and
  `acc.py` (`wait-down`, `suite-state --end`) name an owed `--restore-permissions`; `acc.py
  adb-server` and `acc.py keyboard` give the run sheet its result words.

**Tech Stack:** Rust (tokio, no new crate), Java (helper, plain host-JVM tests), Python 3
(standard library only), systemd's `systemd-run`.

**Spec:** this plan's sections "Defects as verified", "Decisions for the owner" and
"Evidence-gated decision" are the specification (no separate design document: four defects, no
new feature). Also binding: `docs/HANDOFF.md` ("Window audio device acceptance", the paragraph
"Defects found for a follow-up plan"; "Plan 8b device acceptance", its rules; "Known minor
issues", the `(Self-test)` entry), `README.md` ("How lanternd finds adb"), and
`~/.hermes/skills/software-development/lantern-development/references/{host-test-isolation,test-isolation-and-gates,self-test-leak-guard,device-acceptance,phone-platform}.md`.

**Spike:** S12, **not run** (the planning workstream was docs only; no device command). It is
Task 4. The host facts for the adb fix are measured (see "Defects as verified", 1).

**Out of scope:** a rule for telling a real keyboard from a pseudo-keyboard when Lantern has to
pick a fallback (S12 collects the facts; its own follow-up); why the Motorola's selected keyboard
moves during a session ("field finding 2" in HANDOFF; S12 notes what it sees); `KillMode` or any
other change to `lanternd.service`; the adb server's own USB behaviour.

## Base, order and numbers

- **Base:** local `main` `ad92f6f` (window audio merged on Plan 8b). The plan branch starts from
  the newest local `main`.
- **Order:** before the encoder pause plan (`2026-11-27-lantern-encoder-pause.md`, unbuilt on its
  own branch). Reasons: that plan's device run restarts lanternd many times, which is what this
  plan makes safe; and both edit `tools/device_test.py`, `tools/test_device_test.py`,
  `tools/acc.py` and `docs/HANDOFF.md`, where this plan's edits are the smaller ones to rebase
  over. If the pause plan is built first, this plan rebases and every count below shifts by the
  new baseline (the controller rules the numbers in the ledger).
- **Device items: none.** `ITEMS` stays at 60 (window audio 55–60; the pause plan keeps 61–63).
  The run sheet's steps and two `acc.py` words prove the fixes.
- **Spike number S12** (S11 is the pause plan's). **No golden, tray row, settings key or
  protocol change.** Backup directory of the run sheet: `~/lantern-acceptance-fixes`.
- **Baseline:** before Task 1 the controller runs the whole gate at the base and writes the
  counts into the ledger. Expected at `ad92f6f`: cargo 1132 passed, 0 failed, 2 ignored;
  helper and companion host-JVM 511; `test_device_test.py` 342; `test_acc.py` 191;
  `test_kwin_script.py` 27; `test_key_probe.py` 24; `test_audio_leak.py` 13 (the three Python
  counts and 342/191 were counted on 28 Nov at `ad92f6f`; cargo and JVM are HANDOFF's). Each
  task's "Ran N" below is the baseline plus the tests the plan names; a different baseline
  shifts them all.

## Defects as verified (28 Nov, against `ad92f6f` and the PC as it ran)

1. **A lanternd stop ends the adb server (confirmed).** `lanternd.service` has no `KillMode`
   (systemd's default, `control-group`). The first adb client that finds no server starts one
   as its own child, so when that client is lanternd's `adb track-devices`, the server is in
   lanternd's control group and every stop kills it. The journal of 28 Nov 03:10–03:14 shows
   `* daemon not running; starting now` after each of four restarts; the fifth start (03:15:22)
   found a server another program had just started, and from then on the server (still the same
   process hours later) sat in that program's unit and survived fourteen restarts. So the
   defect shows only while lanternd is the one that started the server.
   Measured on this PC, nothing real touched:
   - `systemd-run --user --scope --quiet --collect <cmd>` run from inside a user service puts a
     daemonised child into its own `run-….scope` under `app.slice`, outside the caller's unit;
     the scope goes away with its last process.
   - lanternd's environment has `SYSTEMD_EXEC_PID` equal to its `MainPID`; a shell started by
     another service inherits a `SYSTEMD_EXEC_PID` that is not its own pid.
   - This PC's adb (37.0.1) with `ADB_SERVER_SOCKET=tcp:127.0.0.1:<port>` and no server prints
     `* cannot start server on remote host` and exits 1 without starting anything (run in a
     sandbox with its own network and no USB). adb treats only an empty host or `localhost` as
     local.
   - Same sandbox, a stand-in server answering `host:version` with another version: the client
     sends `host:kill` (as adb always does on a mismatch), then fails to start its own
     (`listening on specified hostname currently unsupported`) and exits 1; no adb process is
     left. So with that address a client of lanternd never puts a server into lanternd's unit,
     also not after a version fight with another tool's adb; the tracker's client ends and
     the next `ensure` starts lanternd's own version in a scope.
2. **After Quit, Lantern's keyboard stays selected (seen once; cause not reproduced).** 28 Nov
   04:17:56, Motorola, unlocked, window audio build: Quit, `session closed` 0.64 s later, the
   phone `RELEASED` (no journal, no helper) 3 s later, then `default_input_method` read
   Lantern's keyboard while `enabled_input_methods` and `stay_on_while_plugged_in` were his.
   So the restore ran to its end and cleared the journal, and the keyboard was Lantern's
   afterwards. The same Quit 23 minutes later on the Plan 8b build compared `SAME`.
   Facts from the acceptance records (kept outside the repository):
   - The Motorola's enabled list has four entries. The first is a pseudo-keyboard (an autofill
     helper that is listed as an input method but is no keyboard); his own keyboard is last.
   - Its `default_input_method` was his keyboard on 22 and 25 Nov and the pseudo-keyboard on
     27 and 28 Nov. Lantern's fallback (`ImeSetup.cleanImeOrig`, `Journal.resetIme`, the
     companion's `ImeWatchdog`) takes the first other enabled entry, which on this phone is
     that pseudo-keyboard. That it was Lantern that moved his default is likely, not shown.
   - So on 28 Nov the journal's original was the pseudo-keyboard, and the restore's order is
     `ime set <original>`, then the enabled list without Lantern.
   Working explanation (**unverified; S12 checks it**): the pseudo-keyboard, once selected,
   hands the role back to the previously used keyboard, which is Lantern's while Lantern is
   still enabled; the restore then removes Lantern from the enabled list, and Android keeps a
   selected keyboard that is not enabled.
   What the code shows without the phone: nothing in `Journal.restore` reads the keyboard
   again after selecting it, so any select that does not hold leaves Lantern's keyboard.
3. **The self-test defect is narrower than reported (confirmed, cause found).**
   `test_two_phones_refuses_before_changing_anything` fails only when `LANTERN_SERIAL=ZD222LMDFV`
   is in the test's environment: `tools/device_test.py` reads `LANTERN_SERIAL` at import, the
   test hard-codes that serial as `OTHER`, the set `{SERIAL, OTHER}` collapses to one phone, the
   refusal does not fire and `two_phones` goes on to the PC clipboard read. No real `qdbus6`
   runs: the test module's seal turns the call into the failure. Under the strace guard: 342
   tests, 0 blocked execs, 1 failure with the variable, none without. Which phones are attached
   plays no part. `test_acc.py`, `test_key_probe.py` and `test_audio_leak.py` pass with the
   tool's `LANTERN_*` variables set (191, 24, 13; 0 blocked execs).
   The same collapse is a small defect of the tool itself: `--pair` with
   `LANTERN_OTHER_SERIAL` equal to `LANTERN_SERIAL` would run a two-phone item on one phone.
4. **`--restore-permissions` cannot be made automatic inside the suite (checked).** A revoke
   kills the companion's process, which also hosts Lantern's keyboard and the link, and every
   suite run ends with lanternd serving the phone again; one original also covers several runs
   of a sheet. The step must stay where lanternd is down (after the Quit's `wait-down`). What
   the tooling lacked: on 28 Nov `acc.py suite-state` answered `READS CLEANLY (1 permission
   original, …)` while a revoke was owed, and nothing else said so. Plan 8b's sheet already has
   the step and a test pins it.

## Decisions for the owner

Sahaj's, **both open** (asked on one card on 28 Nov; it timed out). The plan is safe either
way: neither is done without his word, and the run sheet asks again at D0.

| # | Question | Until he answers |
|---|---|---|
| Q1 | Set the Motorola's default keyboard back to his own keyboard at the desk run (it has read a pseudo-keyboard since 27 Nov)? | Not changed. D1 records it as found and D6 accepts either of his two values |
| Q2 | Allow one `adb kill-server` with lanternd stopped at the desk run (both phones leave adb for a few seconds; one replug may be needed)? | D5 is skipped; HANDOFF then says lanternd's own start of the server was not exercised on this PC |

The planner's calls, each his to overturn:

| # | Call | If he says otherwise |
|---|---|---|
| 1 | The adb server gets a transient scope of its own, started by lanternd through `systemd-run`, only when lanternd is its unit's main process (`SYSTEMD_EXEC_PID`) | a second unit `lantern-adb.service` that `lanternd.service` wants, or `KillMode=process` (both change the unit file, so existing installs need a reinstall) |
| 2 | lanternd's adb clients get `ADB_SERVER_SOCKET=tcp:127.0.0.1:<port>`, so none of them can start a server; only the one start in the scope can | only the start before `track-devices`; a client that runs right after someone else's `kill-server` can then put the server back into lanternd's unit |
| 3 | A user's own `ADB_SERVER_SOCKET` switches all of this off (Lantern leaves his server alone) | override it |
| 4 | The keyboard fix is an end check with a second select; the restore's order stays (keyboard first, then the enabled list) | S12 row D: Lantern leaves the enabled list first (a rewrite of the restore; back to him with the spike's numbers) |
| 5 | The end check costs 0.5 s at each session end that restored the keyboard | another `SETTLE_MS` (S12 may raise it) |
| 6 | The fallback order stays "the other enabled keyboards in list order", though the first can be a pseudo-keyboard | a follow-up plan with S12's facts |
| 7 | No device item; `acc.py adb-server` and `acc.py keyboard` plus the sheet prove the fixes | items 64–65 |
| 8 | `--restore-permissions` stays a sheet step; the tools remind and fail the end check | nothing safer is possible while lanternd serves the phone |

## Evidence-gated decision (above Task 1): what Task 5 builds

Tasks 1, 2, 3 and 6 do not depend on the spike. Task 5 as written is safe in rows A to C; the
row only sets `Journal.SETTLE_MS`. The controller writes the row into the ledger with S12's
numbers.

| S12 shows (Task 4, cases H1–H3) | Task 5 builds | HANDOFF says |
|---|---|---|
| **A.** After `ime set <original>` with Lantern still enabled, the default reads Lantern's again within T ms (any run), and a second select once Lantern is no longer enabled does not come back to Lantern | as written with `SETTLE_MS` = the larger of 500 and twice the largest T, rounded up to 100, at most 2000 | the cause, with the counts |
| **B.** `ime set <original>` exits 0 and the default never leaves Lantern's | as written, `SETTLE_MS` 500 | the cause; the fallback's limit (call 6) |
| **C.** Not reproduced in any run | as written, `SETTLE_MS` 500 | "seen once, not reproduced; the end check covers a select that does not hold" under "Still unverified"; D6 keeps its logcat recorder |
| **D.** The default returns to Lantern's although Lantern is not enabled, or later than 2000 ms after the select | nothing yet: the numbers go to Sahaj as a card (call 4) and his answer is built before the merge | open |
| Not run | Task 5 as written with 500; the branch merges only after S12 has run (the sheet's D2) and its row is applied | "S12 not run" |

## What this plan assumes (check before Task 1, after any rebase)

| # | Assumed (read at `ad92f6f`) | Used by |
|---|---|---|
| P1 | `tools/test_device_test.py`: `_load(env_over)`, `_seal`, module-level `dt = _load()`, `setUpModule`/`tearDownModule` (XDG redirect), `PYTHON`, `patched`; the test `test_two_phones_refuses_before_changing_anything` in `DeviceTestSelfTests` | T1 |
| P2 | `tools/device_test.py` reads exactly five variables from `os.environ`: `LANTERN_SERIAL`, `LANTERN_OTHER_SERIAL`, `LANTERN_MANUAL_WAIT` (import time), `LANTERN_STAY_ON_RESTORED`, `LANTERN_TEST_NESTED` (call time); `two_phones.__init__` starts with `check(OTHER, …)`; `main()` ends with `print(f"{sum(results)}/{len(results)} PASS")`; `read_suite_state(path)` returns `(state, why)`; `suite_state_file()` | T1, T2 |
| P3 | `tools/acc.py`: `cmd_suite_state` (output `SUITE STATE FILE: …`, counts only), `cmd_wait_down`, `lanternd_pids()`, `PROC`, `SUITE_STATE`, `READ_ONLY`, `read3`, `released`, `Refused`/`Unknown`; `tools/test_acc.py`: `World` (`acc`, `quit`, `home`), `mcp_world`, `Plan8aTests` (`setUp`, `assertNoPrivate`), `phone_state`, the scratch `/proc` tree of the `lanternd_pids` tests (`mock.patch.object(acc, "PROC", root)`), `Plan8bSheetTests` with `plan8b_sheet`/`plan8b_steps`/`plan8b_lines`/`plan8b_argv`/`PREFIX8B` | T2, T6 |
| P4 | `host/lantern/src/adb.rs` has four spawn sites (`Command::new(` in `Adb::command`, `remove_forward_blocking`, `devices_text_with`, `track_devices_from`); `adb_locate.rs` and its `adb_locate_tests.rs` show the house pattern for an env-as-value lookup with unit tests | T3 |
| P5 | `host/lantern/tests/cli.rs`: `lantern()`, `no_adb()`, `scratch`, `scratch_xdg`, `stub_desktop_tools`, `no_bus`, `StopOnDrop`, `marker_adb`, `spawn_daemon(dir, path, home, adjust)`; `LANTERN_SERIAL` set makes lanternd start a session on that phone | T3 |
| P6 | Helper: `SettingsBackend` (five methods), `Journal.restore(s, log)` (newest first; `resetIme` after a deleted keyboard), `ImeSetup.ID`, `withoutEnabled`, `Session.close` and `Cleanup.apply` both call `Journal.restore` and keep the journal when it throws; tests are static methods listed in each class's `main`; `SessionTest.FakeSettings` | T5 |
| P7 | `SessionConn::close` (lanternd) waits 3 s for the helper after `bye`, then kills its adb client; the helper's `Cleanup` then finishes the restore | T5 |
| P8 | `spikes/common.py` (`adb`, `shell`, `settings`, `save_private`, `SERIAL` set from `argv`), `spikes/s10_audio.py` as the pattern for phases and `spikes/raw/`; the companion's test screen is switched by the shell-only `TEST_ACTIVITY` broadcast (`device_test.test_activity`) | T4 |

## Global Constraints

- Protocol v1 is untouched: no change under `host/proto`, to `Msg` types or to any golden; no
  change under `android/companion`.
- No new crate, no new Python module outside the standard library, no change to
  `host/lantern/packaging/lanternd.service`.
- No new device item, tray row or settings key; `len(ITEMS)` stays 60.
- Host test isolation is binding (paste `references/host-test-isolation.md` into
  `implementer-common.md`): every spawned `lantern` gets scratch XDG dirs, a dead bus and stub
  tools first on `PATH` with asserted markers. New here: a test that makes lanternd manage the
  adb server puts a stub `systemd-run` first on `PATH`, asserts its marker, and sets
  `ANDROID_ADB_SERVER_PORT` to a port the test owns; no test connects to port 5037 or reaches
  the real `systemd-run`. `lantern()` and `spawn_daemon` remove `SYSTEMD_EXEC_PID`,
  `ADB_SERVER_SOCKET` and `ANDROID_ADB_SERVER_PORT` from every child.
- Every Python self-test file touched is run under the strace guard in its three modes after
  the task (`references/self-test-leak-guard.md`): `INJECTED` 0, and no lanternd SIGTERM.
- Lantern's keyboard is never selected or enabled by a restore, and never becomes a restore
  target; Task 5 changes nothing in `Session.start` or `ImeSetup.changes`.
- The repository is public: no keyboard id or app name of his phones in code, tests, docs or
  spike results. Fixtures use made-up ids (`p/.Pseudo`, `v/.Voice`, `g/.G`). Raw phone reads
  stay in the gitignored `spikes/raw/` and in the backup directory.
- Fingerprint check before and after every full `cargo test` and every tool self-test run, as
  the reference says; the two must be identical.
- Commit style and identity as in the window audio plan's commits (`fix(daemon): …`,
  `fix(helper): …`, `test(device): …`, `fix(acc): …`, `docs(HANDOFF): …`).

## Review Focus

The conditions most likely to bite that the defect list does not name; each has its test in
the task that owns the code.

1. **lanternd run by hand or by a test** (no systemd, or a `SYSTEMD_EXEC_PID` inherited from
   another service), **or another `lantern` command started as a unit's main process** (a
   desktop launcher): nothing may change, no probe, no `systemd-run`, no variable on its adb
   calls (Task 3, `outside_a_unit_the_adb_calls_are_unchanged`,
   `undo_setup_as_a_unit_main_leaves_its_adb_calls_alone`).
2. **`systemd-run` missing, failing or slow** (an early boot, a user manager that does not
   answer): the phones must still appear, with one warning that the server is inside the unit
   (Task 3, `a_failed_scope_start_falls_back_and_says_so`).
3. **The adb server dies while lanternd runs** (another tool's `kill-server`, or a server of
   another adb version, which lanternd's own client kills and cannot replace): the next start
   must again be the scoped one, not an adb client's own (Task 3,
   `a_tracker_that_ends_gets_the_server_ensured_again` and
   `every_adb_client_of_a_unit_main_names_the_loopback_server`).
4. **The helper is killed in the middle of the end check** (lanternd's 3 s limit): `Cleanup`
   must finish from the half-restored state (Task 5,
   `aSecondRestoreAfterAnInterruptedOneFinishes`, `cleanupSelectsAgainAfterAHandBack`).
5. **A sheet that never granted a permission, on a PC whose state file still holds an entry
   from an earlier sheet:** the end check must not fail on an original that was already
   granted (Task 2, the `true`-only case of the `--end` test).

---

### Task 1: The device suite's self-tests ignore the caller's `LANTERN_*` variables

**Files:**
- Modify: `tools/test_device_test.py` (module top, `tearDownModule`, three new tests)
- Modify: `tools/device_test.py` (`two_phones.__init__`)

**Interfaces:**
- Produces: `TOOL_VARS` (module constant in the test file: the sorted `LANTERN_*` names
  `tools/device_test.py` reads from `os.environ`, found by scanning its source for
  `os.environ.get("LANTERN_…")` and `os.environ["LANTERN_…"]`).

- [ ] **Step 1: Show the failure as it was found**

Run: `LANTERN_SERIAL=ZD222LMDFV TMPDIR=$(mktemp -d) python3 -m unittest tools/test_device_test.py -k test_two_phones_refuses_before_changing_anything`
Expected: FAIL, `a self-test reached a subprocess: (['qdbus6', 'org.kde.klipper', '/klipper', 'getClipboardContents'],)`. Without the variable it passes.

- [ ] **Step 2: Write the failing tests** (in `DeviceTestSelfTests`)

```python
def test_the_tools_lantern_variables_are_taken_out_for_the_whole_module(self):
    self.assertLessEqual({"LANTERN_SERIAL", "LANTERN_OTHER_SERIAL", "LANTERN_MANUAL_WAIT",
                          "LANTERN_STAY_ON_RESTORED", "LANTERN_TEST_NESTED"}, set(TOOL_VARS))
    self.assertEqual([v for v in TOOL_VARS if v in os.environ], [])
    self.assertEqual((dt.SERIAL, dt.OTHER, dt.MANUAL_WAIT), ("20e9318", None, 3600))
    self.assertEqual(_load({"LANTERN_SERIAL": "S9"}).SERIAL, "S9")  # a test may still set one

def test_a_pinned_shell_cannot_change_a_selftest(self):
    env = dict(os.environ, LANTERN_SERIAL="ZD222LMDFV", LANTERN_OTHER_SERIAL="20e9318",
               LANTERN_MANUAL_WAIT="1", LANTERN_STAY_ON_RESTORED="3", LANTERN_TEST_NESTED="1",
               TMPDIR=SCRATCH, PYTHONDONTWRITEBYTECODE="1")
    r = subprocess.run([PYTHON, "-m", "unittest", "tools/test_device_test.py",
                        "-k", "test_two_phones_refuses_before_changing_anything",
                        "-k", "test_the_tools_lantern_variables_are_taken_out"],
                       cwd=HERE.parent, env=env, capture_output=True, text=True, timeout=120)
    self.assertEqual(r.returncode, 0, r.stderr[-2000:])
    self.assertIn("Ran 2 tests", r.stderr)

def test_two_phones_refuses_the_same_phone_twice(self):
    calls = []
    with patched(dt, OTHER=dt.SERIAL, sh=lambda *a, **k: calls.append(a)):
        with self.assertRaises(dt.Fail) as refused:
            dt.two_phones()
    self.assertIn("two different phones", str(refused.exception))
    self.assertEqual(calls, [])
```

- [ ] **Step 3: Run them to verify they fail**

Run: `TMPDIR=$(mktemp -d) python3 -m unittest tools/test_device_test.py -k lantern_variables -k pinned_shell -k same_phone_twice`
Expected: 3 failures (`TOOL_VARS` not defined; the child exits 1; no `Fail` raised).

- [ ] **Step 4: Implement**

In `tools/test_device_test.py`, before `dt = _load()`: define `TOOL_VARS` and pop each of them
that is set out of `os.environ` into a module dict; `tearDownModule` puts them back after its
XDG restore. `_load` is unchanged (its `env_over` still applies on top).
In `tools/device_test.py`, `two_phones.__init__`, after the first check:
`check(OTHER != SERIAL, f"two_phones: OTHER is SERIAL ({SERIAL}): --pair needs two different phones (LANTERN_OTHER_SERIAL names the second)")`.

- [ ] **Step 5: Run the whole file four ways**

Run: `TMPDIR=$(mktemp -d) python3 -m unittest tools/test_device_test.py`, then the same with
`LANTERN_SERIAL=ZD222LMDFV LANTERN_OTHER_SERIAL=20e9318 LANTERN_MANUAL_WAIT=1` in front, then
under the strace guard in its three modes.
Expected: `Ran 345 tests`, `OK`, each time; `INJECTED` 0.

- [ ] **Step 6: Commit**

```bash
git add tools/test_device_test.py tools/device_test.py
git commit -m "test(device): the suite's self-tests take the tool's LANTERN_ variables out of their process (a pinned shell made two_phones' refusal test run on); two_phones refuses the same phone twice"
```

### Task 2: A run that owes a permission revoke says so

**Files:**
- Modify: `tools/device_test.py` (two pure functions, the end of `main`)
- Modify: `tools/acc.py` (`cmd_suite_state`, `cmd_wait_down`, the `suite-state` parser)
- Test: `tools/test_device_test.py`, `tools/test_acc.py`

**Interfaces:**
- Produces (`device_test.py`): `owed_revokes(state) -> list[str]` (serials whose
  `post_notifications` original is `False`, in file order);
  `closing_lines(results, path) -> list[str]` (the owed lines, then `N/M PASS` last).
- Produces (`acc.py`): `suite-state --end`; one more line from `wait-down`.

Exact texts:
- Suite, one per owed serial: `OWED <serial>: POST_NOTIFICATIONS granted by the suite; after the last suite run, with lanternd down (the Quit's wait-down): python3 tools/device_test.py --restore-permissions`
- Suite, state file unusable: `OWED ?: the suite state file <path> can't be used (<why>); --restore-permissions refuses it too`
- `suite-state --end`, something owed: `SUITE STATE FILE: OWED (<n> permission revoke(s), <m> agent record(s)): run device_test.py --restore-permissions with lanternd down, then this again` (plural `s` as the existing line forms it; counts only, never a serial), exit 1.
- `wait-down`, after its `DOWN AND RELEASED` line, when `n` > 0: `PERMISSIONS OWED: <n> (lanternd is down now: run -- python3 tools/device_test.py --restore-permissions)`; exit code unchanged.

- [ ] **Step 1: Write the failing tests**

`tools/test_device_test.py`:

```python
def test_owed_revokes_are_the_suites_own_grants(self):
    self.assertEqual(dt.owed_revokes({"post_notifications": {"A": False, "B": True, "C": False}}),
                     ["A", "C"])
    self.assertEqual(dt.owed_revokes({}), [])

def test_closing_lines_end_with_the_summary(self):
    path = Path(SCRATCH) / "closing" / "state.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"post_notifications": {"A": False, "B": True}}))
    lines = dt.closing_lines([True, False, True], path)
    self.assertEqual(lines[-1], "2/3 PASS")
    self.assertEqual(len(lines), 2)
    self.assertTrue(lines[0].startswith("OWED A: POST_NOTIFICATIONS granted by the suite;"))
    self.assertIn("--restore-permissions", lines[0])
    path.unlink()
    self.assertEqual(dt.closing_lines([True], path), ["1/1 PASS"])

def test_closing_lines_say_when_the_state_file_cannot_be_used(self):
    path = Path(SCRATCH) / "closing-bad" / "state.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{not json")
    lines = dt.closing_lines([], path)
    self.assertTrue(lines[0].startswith(f"OWED ?: the suite state file {path} can't be used ("))
    self.assertEqual(lines[-1], "0/0 PASS")
```

`tools/test_acc.py` (in `Plan8aTests`, beside `test_suite_state_reads_cleanly_or_says_unreadable_and_never_touches_it`; `X` is the module's first serial):

```python
def test_suite_state_end_fails_while_something_is_owed(self):
    f = self.w.home / ".local/state/lantern-device-test/state.json"
    self.assertEqual(self.w.acc("suite-state", "--end")[0], 0)          # no file
    f.parent.mkdir(parents=True)
    f.write_text(json.dumps({"post_notifications": {X: True}}))          # granted before: not owed
    self.assertEqual(self.w.acc("suite-state", "--end")[0], 0)
    for body, n, m in (({"post_notifications": {X: False}}, 1, 0),
                       ({"agent_owed": {"dumps": [], "windows": [{"key": "k"}]}}, 0, 1)):
        f.write_text(json.dumps(body))
        rc, out = self.w.acc("suite-state", "--end")
        self.assertEqual(rc, 1, out)
        self.assertTrue(out.startswith(f"SUITE STATE FILE: OWED ({n} permission revoke"), out)
        self.assertNotIn(X, out)
        self.assertEqual(self.w.acc("suite-state")[0], 0)                # without --end: as before
    self.assertEqual(json.loads(f.read_text()), body)                    # never written

def test_wait_down_names_an_owed_revoke(self):
    self.w.quit()
    rc, out = self.w.acc("wait-down", X, "--secs", "1")
    self.assertEqual((rc, len(out.strip().splitlines())), (0, 1), out)
    f = self.w.home / ".local/state/lantern-device-test/state.json"
    f.parent.mkdir(parents=True)
    f.write_text(json.dumps({"post_notifications": {X: False}}))
    rc, out = self.w.acc("wait-down", X, "--secs", "1")
    self.assertEqual(rc, 0, out)
    self.assertEqual(out.strip().splitlines()[1],
                     "PERMISSIONS OWED: 1 (lanternd is down now: run -- python3 "
                     "tools/device_test.py --restore-permissions)")
```

- [ ] **Step 2: Run them to verify they fail**

Run: `TMPDIR=$(mktemp -d) python3 -m unittest tools/test_device_test.py -k owed -k closing_lines` and `python3 -m unittest tools/test_acc.py -k suite_state_end -k wait_down_names`
Expected: 3 errors (`owed_revokes`, `closing_lines` missing) and 2 failures (`--end` unknown; one line only).

- [ ] **Step 3: Implement**

`device_test.py`: the two functions (`closing_lines` reads the file with `read_suite_state`);
`main`'s last `print` becomes one `print` per line of
`closing_lines(results, suite_state_file())`. `acc.py`: `cmd_suite_state` keeps its three
existing outputs byte for byte without `--end`; with `--end` it returns the OWED line and 1
when a `False` original or an agent record is left. `cmd_wait_down` prints the second line
only on its `DOWN AND RELEASED` path and only for a readable file with `n` > 0.

- [ ] **Step 4: Run both files and the guard**

Run: `TMPDIR=$(mktemp -d) python3 -m unittest tools/test_device_test.py` → `Ran 348 tests`, `OK`.
Run: `python3 -m unittest tools/test_acc.py` → `Ran 193 tests`, `OK`.
Both under the strace guard, three modes: `INJECTED` 0.

- [ ] **Step 5: Commit**

```bash
git add tools/device_test.py tools/acc.py tools/test_device_test.py tools/test_acc.py
git commit -m "fix(acc, device): a run that owes --restore-permissions says so (the suite's last lines, wait-down, suite-state --end); READS CLEANLY no longer reads as nothing owed"
```

### Task 3: lanternd keeps the adb server out of its own unit

**Files:**
- Create: `host/lantern/src/adb_server.rs`, `host/lantern/src/adb_server_tests.rs`
- Modify: `host/lantern/src/lib.rs` (one line), `host/lantern/src/adb.rs` (four spawn sites,
  the tracker loop), `host/lantern/src/daemon/mod.rs` (`run()`, one line),
  `host/lantern/src/adb_tests.rs` (one test)
- Test: `host/lantern/tests/cli.rs`

**Interfaces:**
- Produces (`adb_server.rs`):

```rust
pub const DEFAULT_PORT: u16 = 5037;
pub const PROBE_LIMIT: Duration = Duration::from_millis(500);
pub const START_LIMIT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy { Unmanaged, Managed { port: u16 } }

/// What `decide` reads (a value, so tests need not touch the process env). Empty = unset.
pub struct Env {
    pub exec_pid: Option<OsString>,      // SYSTEMD_EXEC_PID
    pub pid: u32,                        // std::process::id()
    pub server_socket: Option<OsString>, // ADB_SERVER_SOCKET
    pub server_port: Option<OsString>,   // ANDROID_ADB_SERVER_PORT
}
impl Env { pub fn from_process() -> Self }

pub fn decide(env: &Env) -> Policy;
pub fn manage(env: &Env) -> Policy;                         // the daemon only: stores decide(env), once
pub fn policy() -> Policy;                                  // what manage stored; Unmanaged before it
pub fn client_socket(policy: Policy) -> Option<String>;    // Some("tcp:127.0.0.1:<port>")
pub fn apply(command: &mut tokio::process::Command);       // sets ADB_SERVER_SOCKET when managed
pub fn apply_std(command: &mut std::process::Command);
pub fn scope_argv(adb: &OsStr, port: u16) -> Vec<OsString>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ensured { Unmanaged, Present, Started, StartedInUnit, Failed }
pub async fn ensure(adb: &OsStr) -> Ensured;
```

Rules the signatures do not determine:
- `manage` is called in one place, the first line of `daemon::run()`, with
  `Env::from_process()`; every other subcommand (`undo-setup` runs adb too) never calls it, so
  a `lantern` started as the main process of a desktop launcher's unit stays unmanaged.
- `decide`: `server_socket` set → `Unmanaged`. Else `exec_pid` parses as a number equal to
  `pid` → `Managed { port }`, where `port` is `server_port` parsed as 1..=65535, else 5037.
  Anything else → `Unmanaged`.
- `scope_argv` is exactly: `systemd-run --user --scope --quiet --collect
  --description=adb server (started by Lantern) -- <adb> -P <port> start-server` (the
  description is one argument).
- `ensure`: `Unmanaged` at once when not managed. Else connect to `127.0.0.1:<port>` within
  `PROBE_LIMIT`: connected → `Present`. Else run `scope_argv` (stdin, stdout, stderr null;
  killed past `START_LIMIT` or when dropped; **no** `ADB_SERVER_SOCKET` on it): exit 0 →
  `Started`, logged at info as `adb server started outside lanternd's unit`. Any other end
  (spawn error, non-zero, time limit) → run `<adb> -P <port> start-server` the same way: exit 0
  → `StartedInUnit`, with one warning `adb server started inside lanternd's unit (systemd-run
  failed); a lanternd stop ends it`; else `Failed`, one warning. Both warnings once per
  stretch of failures, as the tracker's spawn error is.
- `adb.rs`: each of the four spawn sites calls `adb_server::apply` or `apply_std` on its
  command; `track_devices_from` resolves `program()` once per loop turn and awaits
  `adb_server::ensure` with it before spawning `track-devices` with the same value.

- [ ] **Step 1: Write the failing unit tests**

`host/lantern/src/adb_server_tests.rs` (`e(exec_pid, pid, socket, port)` builds an `Env` from
`Option<&str>`s):

```rust
#[test]
fn managed_only_as_the_units_main_process() {
    assert_eq!(decide(&e(Some("4242"), 4242, None, None)), Policy::Managed { port: 5037 });
    assert_eq!(decide(&e(Some("4242"), 4243, None, None)), Policy::Unmanaged); // a child, a test
    assert_eq!(decide(&e(None, 4242, None, None)), Policy::Unmanaged);         // run by hand
    assert_eq!(decide(&e(Some("abc"), 4242, None, None)), Policy::Unmanaged);
    assert_eq!(decide(&e(Some(""), 4242, None, None)), Policy::Unmanaged);
}
#[test]
fn a_bad_or_missing_port_is_5037() {
    assert_eq!(decide(&e(Some("7"), 7, None, Some("5038"))), Policy::Managed { port: 5038 });
    for bad in ["0", "70000", "x", ""] {
        assert_eq!(decide(&e(Some("7"), 7, None, Some(bad))), Policy::Managed { port: 5037 });
    }
}
#[test]
fn his_own_server_socket_is_left_alone() {
    assert_eq!(decide(&e(Some("7"), 7, Some("tcp:localhost:5037"), None)), Policy::Unmanaged);
}
#[test]
fn client_socket_is_the_loopback_address() {
    assert_eq!(client_socket(Policy::Managed { port: 5038 }).as_deref(), Some("tcp:127.0.0.1:5038"));
    assert_eq!(client_socket(Policy::Unmanaged), None);
}
#[test]
fn scope_argv_is_exact() {
    let argv: Vec<String> = scope_argv(OsStr::new("/x/adb"), 5038)
        .iter().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!(argv, ["systemd-run", "--user", "--scope", "--quiet", "--collect",
        "--description=adb server (started by Lantern)", "--", "/x/adb", "-P", "5038", "start-server"]);
}
```

`host/lantern/src/adb_tests.rs`:

```rust
/// Every place adb.rs starts an adb gives it the client environment (four today).
#[test]
fn every_adb_spawn_site_applies_the_client_environment() {
    let src = include_str!("adb.rs");
    assert_eq!(src.matches("Command::new(").count(), 4);
    assert_eq!(src.matches("adb_server::apply").count(), 4);
}
```

- [ ] **Step 2: Write the failing daemon tests** (`host/lantern/tests/cli.rs`)

New helpers beside `marker_adb` and `spawn_daemon`:
- `env_adb(path, marker, list)`: an adb stub that appends `<ADB_SERVER_SOCKET or empty>|<args>`
  per call; on `track-devices` it prints `list` (a full track-devices message, `"0000"` for no
  phone) and idles; `start-server` exits 0; every other call exits 1.
- `systemd_run_stub(bin, marker, ok)`: a `systemd-run` in `bin` that appends its arguments to
  `marker`; with `ok` it then runs the words after `--` and exits with their status, without
  it exits 1.
- `spawn_unit_main(dir, path, home, adjust)`: as `spawn_daemon`, but the daemon is started as
  `/bin/sh -c 'export SYSTEMD_EXEC_PID=$$; exec "$@"' sh <lantern> daemon`, so the variable
  names the daemon's own pid. `as_unit_main(command)` is the same wrapper for any `lantern`
  command line.
- `free_port()`: binds `127.0.0.1:0`, returns the port and drops the listener.
- `lantern()` and `spawn_daemon` additionally remove `SYSTEMD_EXEC_PID`, `ADB_SERVER_SOCKET`
  and `ANDROID_ADB_SERVER_PORT`.

Each test: scratch dir, `stub_desktop_tools`, `PATH` = the stub dir only (plus `/usr/bin:/bin`
after it where `sh` needs it), `LANTERN_ADB` = the stub adb, `ANDROID_ADB_SERVER_PORT` = `P`
from `free_port()`; waits (10 s deadline, polled) for the lines it names, then stops the
daemon and asserts. `L` is the adb marker's lines, `R` the `systemd-run` marker's.

| Test | Set-up | Asserts |
|---|---|---|
| `unit_main_starts_the_adb_server_in_a_scope_before_tracking` | `spawn_unit_main`, stub `ok` | `R[0]` is `--user --scope --quiet --collect --description=adb server (started by Lantern) -- <adb> -P <P> start-server`; `L[0]` is `\|-P <P> start-server`; `L[1]` is `tcp:127.0.0.1:<P>\|track-devices`; stderr has `adb server started outside lanternd's unit` |
| `unit_main_with_a_server_listening_starts_none` | as above, the test holds a `TcpListener` on `P` | `R` absent; `L[0]` is `tcp:127.0.0.1:<P>\|track-devices`; no `start-server` line |
| `outside_a_unit_the_adb_calls_are_unchanged` | `spawn_daemon` with `SYSTEMD_EXEC_PID=1` set by `adjust` (not its pid) | `R` absent; `L[0]` is `\|track-devices` |
| `a_failed_scope_start_falls_back_and_says_so` | `spawn_unit_main`, stub not `ok` | `R` has one line; `L[0]` is `\|-P <P> start-server`; `L[1]` is `tcp:127.0.0.1:<P>\|track-devices`; stderr has exactly one line with `adb server started inside lanternd's unit` |
| `his_own_adb_server_socket_is_passed_through` | `spawn_unit_main`, `ADB_SERVER_SOCKET=tcp:localhost:<P>` | `R` absent; `L[0]` is `tcp:localhost:<P>\|track-devices` |
| `a_tracker_that_ends_gets_the_server_ensured_again` | `spawn_unit_main`, stub `ok`, an adb stub whose first `track-devices` prints `0000` and exits, later ones idle (it tells the first from a marker file it creates) | `R` has at least 2 lines; every `track-devices` line in `L` comes after a `start-server` line |
| `undo_setup_as_a_unit_main_leaves_its_adb_calls_alone` | `lantern undo-setup` through `as_unit_main`, stub `ok`, scratch XDG dirs and a dead bus as the other `undo_setup_*` tests | it exits non-zero (the stub's `devices` fails); `R` absent; `L[0]` is `\|devices` |
| `every_adb_client_of_a_unit_main_names_the_loopback_server` | `spawn_unit_main`, stub `ok`, `list` = one phone `SER` in state `device` (`000bSER\tdevice\n`), `LANTERN_SERIAL=SER` | within 10 s `L` has a line containing `-s SER`; every line of `L` except the `start-server` ones starts with `tcp:127.0.0.1:<P>\|` |

- [ ] **Step 3: Run to verify they fail**

Run: `cd host && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --offline -p lantern adb_server 2>&1 | tail -5; cargo test --offline -p lantern --test cli unit_main 2>&1 | tail -5`
Expected: does not compile (`adb_server` missing).

- [ ] **Step 4: Implement `adb_server.rs`, wire `adb.rs` and `daemon::run()`, add `pub mod adb_server;` to `lib.rs`**

`manage` logs once at info when managed: `adb server: managed port=<port>`. The module's
doc comment states the three measured facts from "Defects as verified", 1.

- [ ] **Step 5: Run the tests, the whole workspace, clippy and fmt**

Run: `cargo test --workspace --offline --no-fail-fast 2>&1 | grep -E '^test result|FAILED|panicked'`
Expected: sums to 1146 passed, 0 failed, 2 ignored (14 new: 5 + 1 + 8).
Run: `cargo clippy --workspace --offline --all-targets -- -D warnings && cargo fmt --check` → clean.
Run each of the eight new `cli.rs` tests 20 times in a loop: 20 of 20.
One deliberate break per rule, each caught by the named test and restored (`touch` the file
after restoring): drop `ensure` from the tracker loop; drop one `apply`; make `decide` ignore
`pid`; put `ADB_SERVER_SOCKET` on the start command; skip the fallback; let `policy()` decide
by itself without `manage`.

- [ ] **Step 6: Commit**

```bash
git add host/lantern/src/adb_server.rs host/lantern/src/adb_server_tests.rs host/lantern/src/lib.rs host/lantern/src/adb.rs host/lantern/src/adb_tests.rs host/lantern/tests/cli.rs
git commit -m "fix(daemon): lanternd as its unit's main process starts a missing adb server in a scope of its own and gives its adb clients a server address they cannot start one from, so a lanternd stop no longer ends the adb server"
```

### Task 4: Spike S12: what the Motorola does with a selected keyboard (phone step)

Runs when the Motorola is free and unlocked and Sahaj is at the desk (the run sheet's D0 card
covers it; D2 is this task if it has not run before). It needs no product code. Phone rules as
in every spike brief (`lantern-development` skill, "Spike any new phone-side interaction"):
the operator's shared-phone gate before each phase, passive reads only while the phone is
locked or in use, originals recorded before the first change, a before/after table, nothing
left behind, no reboot, no sleep key, lanternd and `lantern status` left as found.

**Files:**
- Create: `spikes/s12_ime_restore.py`
- Modify: `docs/spikes/RESULTS.md` (a section "S12 Keyboard restore on the Motorola
  (<date>)"), `spikes/README.md` (one line)

**Interfaces:**
- Produces: `python3 spikes/s12_ime_restore.py <serial> baseline|handback|restore|check`; raw
  reads under `spikes/raw/s12_<serial>_<ns>/` (gitignored); the outcome row (A, B, C or D) and
  the largest hand-back time T for the table above Task 1.

- [ ] **Step 1: Write the script**

- `baseline` (passive): saves `default_input_method`, `enabled_input_methods`,
  `input_methods_subtype_history` and `dumpsys input_method` with `save_private`; prints only
  counts and kinds (`his default is entry <n> of <m>`, `Lantern's keyboard enabled: yes|no`).
  Refuses a second baseline while one exists.
- `handback` refuses (changing nothing) unless: the phone is unlocked; no Lantern session is on
  it (no `/data/local/tmp/lantern-session.json`, no helper process, and `lantern status` does
  not list it `starting`, `ready`, `retrying` or `reconnecting`: the operator disconnects it in
  Lantern first and puts that back afterwards); the baseline exists; Lantern's keyboard is not
  enabled. Then, with a `finally` that runs `restore`:
  - **H1** (5 runs): `ime enable` and `ime set` Lantern's keyboard, wait 2 s; `ime set
    <baseline default>`; read `default_input_method` every 100 ms for 3 s; write the baseline
    enabled list back (one quoted argument); read every 100 ms for 2 s more. Per run: the
    select's exit status; whether any read after the select was Lantern's and the first such
    time in ms; the kind of the last read (`original`, `Lantern`, `other`).
  - **H2** (5 runs): as H1 with a text field focused on the phone's own screen (the
    companion's test screen, enabled by its `TEST_ACTIVITY` broadcast, started on display 0,
    disabled again in the `finally`).
  - **H3** (after every H1/H2 run that ended on Lantern's): `ime set <baseline default>` once
    more, read every 100 ms for 3 s: did it hold, and the kind it ended on.
  - **H4** (once, passive on the saved `dumpsys`): the field names in which the first enabled
    entry differs from his keyboard's entry (names only, for the follow-up of call 6).
- `restore`: the enabled list and the default exactly as the baseline; verifies both 3 s later
  and prints `AS FOUND` or `DEFAULT NOT HELD: reads <kind>` (then nothing more is tried: Q1 is
  his). `check`: the before/after table for the three settings and `/data/local/tmp`.

- [ ] **Step 2: Dry check without a phone**

Run: `python3 spikes/s12_ime_restore.py no-such-serial baseline`
Expected: an error naming the serial; nothing else.

- [ ] **Step 3: Run it on the Motorola** (DEFERRED until he is at the desk)

`baseline`, `handback`, `check`. Expected: `check` prints every row `same`; `adb devices`,
`lsusb` and `lantern status` as before.

- [ ] **Step 4: Record and rule**

RESULTS.md gets the counts per case (runs, runs that read Lantern's after the select, smallest
and largest first time, end kinds, H3 held or not, H4's field names) and the row. No keyboard
id. The controller writes the row and `SETTLE_MS` into the ledger.

- [ ] **Step 5: Commit**

```bash
git add spikes/s12_ime_restore.py spikes/README.md docs/spikes/RESULTS.md
git commit -m "docs(spikes): S12, what the Motorola does after a keyboard is selected while Lantern's is still enabled (counts and the outcome row for the keyboard restore)"
```

### Task 5: A restore never ends with Lantern's keyboard selected

**Files:**
- Modify: `android/helper/src/dev/lantern/helper/SettingsBackend.java`,
  `android/helper/src/dev/lantern/helper/Journal.java`
- Test: `android/helper/test/dev/lantern/helper/JournalTest.java`, `CleanupTest.java`,
  `SessionTest.java` (`FakeSettings` only)

**Interfaces:**
- Consumes: the row and `SETTLE_MS` from Task 4's ruling (500 when not run).
- Produces:
  - `SettingsBackend`: `default void settle(long ms)` (sleeps; an interrupt restores the flag
    and returns). `ShellSettings` keeps the default.
  - `Journal`: `static final long SETTLE_MS = 500;`, `static final int MAX_KEYBOARD_TRIES = 3;`
  - `SessionTest.FakeSettings`: `final List<Long> settles` (its `settle` records and does not
    sleep, and is not added to `writes`); `UnaryOperator<String> onSelect` (null: a select
    lands as asked; else the id that becomes the default for the asked one, `null` for "no
    change").

The end check (an algorithm the tests do not fully determine). It runs once per `restore`,
after the last entry and after `resetIme`, and only when this restore selected or deleted the
keyboard; `target` is what it selected (`null` when it deleted the key):

```java
private static void settleKeyboard(SettingsBackend s, Consumer<String> log, String target) {
    List<String> tried = new ArrayList<>();
    boolean targetAgain = target != null;
    for (int n = 0; n <= MAX_KEYBOARD_TRIES; n++) {
        s.settle(SETTLE_MS);
        if (!ImeSetup.ID.equals(s.get(IME_NS, IME_KEY))) {
            return;
        }
        if (n == MAX_KEYBOARD_TRIES) {
            break;
        }
        String pick = targetAgain ? target : nextEnabled(s.get(IME_NS, ENABLED_KEY), target, tried);
        targetAgain = false;
        if (pick == null) {
            break;
        }
        tried.add(pick);
        log.accept("journal: the Lantern keyboard is selected again after the restore; selecting " + pick);
        try {
            s.selectIme(pick);
        } catch (RuntimeException e) {
            log.accept("journal: selecting " + pick + " failed: " + e);
        }
    }
    s.delete(IME_NS, IME_KEY);
    log.accept("journal: no keyboard held after the restore; default_input_method removed");
    if (ImeSetup.ID.equals(s.get(IME_NS, IME_KEY))) {
        throw new IllegalStateException("the Lantern keyboard is still selected after the restore");
    }
}
```

`nextEnabled(list, target, tried)`: the component of the first entry of `list` that is not
Lantern's, not `target` and not in `tried`; `null` when there is none. The last resort is the
delete alone, never `ime reset`: with other keyboards enabled, `ime reset` would also put his
enabled list back to the system's defaults (as `resetIme`'s own comment says). The throw joins the
restore's "first failure is rethrown after the last entry" rule, so the journal is kept and
`Cleanup` tries again.

- [ ] **Step 1: Write the failing tests**

`JournalTest` (register each in `main`). `ID` is `ImeSetup.ID`; `two(orig)` is the journal
`[e("secure","enabled_input_methods", orig, orig + ":" + ID), e("secure","default_input_method","p/.Pseudo", ID)]`;
`phone(s, list)` puts `list + ":" + ID` as the enabled list and `ID` as the default.
`handBack(s)` sets `s.onSelect = id -> id.equals("p/.Pseudo") && s.get("secure","enabled_input_methods").contains(ID) ? ID : id`.

| Test | Given | Asserts |
|---|---|---|
| `handedBackKeyboardIsSelectedAgain` | `phone(s, "p/.Pseudo:v/.Voice:g/.G")`, `handBack(s)`, restore `two("p/.Pseudo:v/.Voice:g/.G")` | `writes` = `[selectIme p/.Pseudo, put secure/enabled_input_methods=p/.Pseudo:v/.Voice:g/.G, selectIme p/.Pseudo]`; default `p/.Pseudo`; `settles` = `[500, 500]`; the log has `journal: the Lantern keyboard is selected again after the restore; selecting p/.Pseudo` |
| `aKeyboardThatNeverTakesFallsBackInListOrder` | same phone; `onSelect` = `id -> id.equals("p/.Pseudo") ? null : id` | `writes` ends `…, selectIme p/.Pseudo, selectIme v/.Voice]` (4 writes); default `v/.Voice`; `settles` = `[500, 500, 500]` |
| `noKeyboardHoldingEndsWithNoneSelected` | `phone(s, "p/.Pseudo:g/.G")`; `onSelect` = `id -> null`; restore `two("p/.Pseudo:g/.G")` | returns normally; `writes` = `[selectIme p/.Pseudo, put secure/enabled_input_methods=p/.Pseudo:g/.G, selectIme p/.Pseudo, selectIme g/.G, delete secure/default_input_method]` (no `resetIme`); `settles` = `[500, 500, 500]`; the default is absent; the log has `journal: no keyboard held after the restore; default_input_method removed` |
| `aRestoreThatHeldSettlesOnce` | `phone(s, "p/.Pseudo:g/.G")`, no hook | `writes` = `[selectIme p/.Pseudo, put secure/enabled_input_methods=p/.Pseudo:g/.G]`; `settles` = `[500]` |
| `noSettleWithoutAKeyboardChange` | (a) a journal with only `global/stay_on_while_plugged_in`; (b) `two(…)` on a phone whose default is `u/.User` | `settles` empty in both; in (b) no `selectIme` in `writes` |
| `stillLanternAfterEverythingThrows` | as `noKeyboardHoldingEndsWithNoneSelected`, with a `FakeSettings` whose `delete` of `secure/default_input_method` does nothing | `restore` throws `IllegalStateException` whose message contains `the Lantern keyboard is still selected`; the enabled list is restored all the same |
| `aSecondRestoreAfterAnInterruptedOneFinishes` | the enabled list already `p/.Pseudo:g/.G` (no Lantern), default `ID`; restore `two("p/.Pseudo:g/.G")` | `writes` = `[selectIme p/.Pseudo]`; default `p/.Pseudo`; `settles` = `[500]` |

`CleanupTest`: `cleanupSelectsAgainAfterAHandBack`: `Cleanup.apply` with the first row's phone,
journal and `handBack`, a `FakePower` and a store: the default ends `p/.Pseudo`, the store is
cleared, and the log has `cleanup: journal restored`.

- [ ] **Step 2: Run to verify they fail**

Run: `source ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py helper 2>&1 | grep -E 'FAIL|Test: '`
Expected: compile errors (`settles`, `onSelect`), then, with only the fake's two fields added,
7 `FAIL JournalTest.…` lines and 1 `FAIL CleanupTest.…`.

- [ ] **Step 3: Implement**

`SettingsBackend.settle`; in `Journal.restore` remember whether the keyboard entry took the
restore branch and its target, and call `settleKeyboard` last (before the rethrow of the first
failure; its own throw counts as a failure when there is none). Every other test backend that
reaches a keyboard restore (`ImeSetupTest`, `JournalStoreTest`) overrides `settle` to do
nothing, so no test sleeps.

- [ ] **Step 4: Run the helper build and its tests**

Run: `python3 tools/build.py helper 2>&1 | grep -E '^[A-Za-z]+Test: [0-9]+ passed|FAIL'`
Expected: no `FAIL`; with the companion's tests the host-JVM total is 519 (511 + 8). The
existing `JournalTest` and `SessionTest` cases pass unchanged (their `writes` lists do not
contain settles). The helper's build time grows by less than 2 s.
Deliberate breaks, each caught and restored: drop the `settleKeyboard` call
(`handedBackKeyboardIsSelectedAgain`); let `nextEnabled` skip nothing that was tried
(`noKeyboardHoldingEndsWithNoneSelected`); drop the final throw
(`stillLanternAfterEverythingThrows`); settle also when nothing was selected
(`noSettleWithoutAKeyboardChange`).

- [ ] **Step 5: Rebuild the embedded jar and run the host tests that load it**

Run: `python3 tools/build.py helper && cd host && cargo test --workspace --offline --no-fail-fast 2>&1 | grep -E '^test result|FAILED|panicked'`
Expected: 1146 passed, 0 failed, 2 ignored (the helper's hash in fixtures follows the build as
before).

- [ ] **Step 6: Commit**

```bash
git add android/helper/src/dev/lantern/helper/SettingsBackend.java android/helper/src/dev/lantern/helper/Journal.java android/helper/test/dev/lantern/helper
git commit -m "fix(helper): a restore that selected the keyboard reads it again after a settle and, while Lantern's is still the selected one, selects again, falls back through the enabled keyboards and at last leaves none; it returns normally only when Lantern's keyboard is not selected"
```

### Task 6: The run sheet, its two words, and the docs

**Files:**
- Modify: `tools/acc.py` (`adb-server`, `keyboard`), `tools/test_acc.py`
- Modify: `docs/HANDOFF.md`, `README.md`

**Interfaces:**
- Consumes: Task 3's log lines and behaviour, Task 5's behaviour and `SETTLE_MS`, Task 2's
  `suite-state --end`, S12's row.
- Produces:
  - `acc.py adb-server [--record | --compare]`. It finds this user's adb servers under `PROC`
    (argv[0] named `adb`, with the arguments `fork-server` and `server`) and reads each one's
    `/proc/<pid>/cgroup`. Words: `OUTSIDE LANTERND'S UNIT (pid <n>, <last element of its
    cgroup path>)` exit 0; `INSIDE LANTERND'S UNIT (pid <n>): a lanternd stop ends this adb
    server` exit 1 (the path ends in `/lanternd.service`); `NO ADB SERVER` exit 1; more than
    one, or anything unreadable: `UNKNOWN: …` exit 2. `--record` also writes
    `adb-server.json` (`pid`, and the start time from `/proc/<pid>/stat`) into the backup
    directory; `--compare` prints `SAME ADB SERVER (pid <n>)` exit 0 or `DIFFERENT ADB SERVER:
    recorded pid <a>, now <b or none>` exit 1. In `READ_ONLY`.
  - `acc.py keyboard <serial> [--select-file <file>]`. Read only: `KEYBOARD OK: <serial>:
    Lantern's is neither selected nor enabled` exit 0; `LANTERN KEYBOARD LEFT: <serial>:
    selected` / `… enabled` / `… selected and enabled` exit 1; a phone with a session live:
    `NOT COMPARED` as `same3` words it; unreadable: `UNKNOWN`. With `--select-file` (Q1 only;
    the file is in the backup directory and holds one keyboard id): refuses unless the phone
    is `RELEASED`, the id is in the enabled list and is not Lantern's; runs `ime set` with the
    id as one quoted argument, reads the default 2 s later and prints `SELECTED` (exit 0) or
    `NOT HELD` (exit 1). Never prints an id. Not in `READ_ONLY`.

- [ ] **Step 1: Write the failing tool tests** (`tools/test_acc.py`, a new class `FixesTests`
  with `setUp = Plan8aTests.setUp`; a scratch `/proc` tree patched in as `acc.PROC`, as the
  `lanternd_pids` tests do)

| Test | Asserts |
|---|---|
| `test_adb_server_says_inside_outside_or_none` | a server whose cgroup ends `/app.slice/run-p1-i2.scope` → exit 0 and `OUTSIDE LANTERND'S UNIT (pid 77, run-p1-i2.scope)`; ending `/app.slice/lanternd.service` → exit 1 and `INSIDE LANTERND'S UNIT (pid 77)`; none → exit 1, `NO ADB SERVER` |
| `test_adb_server_never_guesses` | two servers, or a cgroup file that cannot be read → exit 2 and `UNKNOWN`; a process named `adb` without `fork-server` is not a server |
| `test_adb_server_record_and_compare` | `--record`, then `--compare` → `SAME ADB SERVER (pid 77)`; another pid, or the same pid with another start time → exit 1, `DIFFERENT ADB SERVER`; `--compare` with no record → `REFUSED` |
| `test_keyboard_says_when_lanterns_is_left` | the four states (neither, selected, enabled, both) give the four lines and exit codes; a live session → `NOT COMPARED`; no keyboard id in any output (`assertNoPrivate`) |
| `test_keyboard_is_unknown_when_the_phone_cannot_be_read` | the phone not attached → exit 2, `UNKNOWN` |
| `test_keyboard_select_file_refuses_and_selects` | refuses (nothing sent to the phone) for a live session, an id not in the enabled list, Lantern's id, and a file outside the backup directory; a good id → the phone's default is that id and the line is `SELECTED`; a phone that does not keep it → `NOT HELD`, exit 1 |

- [ ] **Step 2: Run to verify they fail, implement, run again**

Run: `python3 -m unittest tools/test_acc.py -k FixesTests` → 6 errors (unknown subcommands);
after the implementation → 6 pass.

- [ ] **Step 3: Write the run sheet into `docs/HANDOFF.md`**

A new section "### Restart and restore fixes device acceptance (pending)" above the window
audio one. It follows the Plan 8b sheet's rules (one command per line; result words; the
Motorola gate before every Motorola step and every lanternd restart; a fresh `journal pin`
right before every line that can start a Motorola session or stop lanternd; `attached
<serial>` first; the operator does every click; raw `adb` only through `run --` and only as
written). Every line is `python3 tools/acc.py --dir ~/lantern-acceptance-fixes <subcommand>`.
Its steps:

| Step | Lines, in order | Pass | Sahaj | PIN |
|---|---|---|---|---|
| **D0** Tell him (one card before D1) | what runs and its cost: lanternd restarts about ten times (every Lantern window closes); the Motorola must be unlocked for D2 and D6; Q1 and Q2 with their choices, if still open | his answers recorded in the backup directory (`q1.txt`, `q2.txt`) | answers; unlocks the Motorola when asked | his own unlock only |
| **D1** Records (read only) | `record-pc`; `record 20e9318`; `record ZD222LMDFV`; `phone-lock <each> --record`; `adb-server`; `keyboard <each>`; `suite-state` | each prints its word; `adb-server` may read either way on the old build | none | none |
| **D1b** Only with Q1 = yes, before D1's `record ZD222LMDFV` | `journal pin`; `disconnect ZD222LMDFV`; `wait-released ZD222LMDFV`; `keyboard ZD222LMDFV --select-file his-keyboard.txt` (the operator writes the id into the file from the phone's enabled list; he names the keyboard on the card); after D1's record: `connect ZD222LMDFV`; `settle ZD222LMDFV ready` | `RELEASED`, `SELECTED`, `SETTLED` | names his keyboard | none |
| **D2** S12, if Task 4 has not run | `journal pin`; `disconnect ZD222LMDFV`; `wait-released ZD222LMDFV`; Task 4's Step 3 (each line through `run --log s12-….log --`); `connect ZD222LMDFV`; `settle ZD222LMDFV ready`; then Task 4's Step 4 and the `SETTLE_MS` follow-up commit if the row asks for one | `RELEASED`; `check` all `same`; `SETTLED`; a row ruled | unlocked phone | none typed by the tool |
| **D3** Install | `journal pin`; `run --log install.log -- python3 tools/build.py install`; `settle <each> <state D1 found>` | `EXIT 0`, `SETTLED` | none | Lantern's saved-PIN attempt at a session start on a locked Motorola (as the Plan 8b sheet says) |
| **D4** The adb server outlives lanternd | `adb-server --record`; then twice, 60 s apart: `journal pin`, `run -- systemctl --user restart lanternd`, `settle …`; then `adb-server --compare`; `attached <each>`; then `journal pin`; `run --log items.log -- env LANTERN_SERIAL=ZD222LMDFV python3 -u tools/device_test.py --only 1 7 35` (item 7 signals every process of the unit, item 35 restarts lanternd with the early boot `PATH`); `settle …`; `adb-server --compare` | `OUTSIDE LANTERND'S UNIT` at the record; `SAME ADB SERVER` twice; `3/3 PASS` | Motorola unlocked | as D3 |
| **D5** lanternd's own start of the server. **Only with Q2 = yes** | `journal pin`; the tray's Quit; `wait-down <both>`; `run -- adb kill-server`; `adb-server` (`NO ADB SERVER`); `run -- systemctl --user start lanternd`; `settle …`; `adb-server`; `attached <each>` (60 s) | `OUTSIDE LANTERND'S UNIT (pid …, run-….scope)`; both attached | one replug if a phone is not back after 60 s (the one physical step) | as D3 |
| **D6** Quit gives the keyboard back (Motorola unlocked, connected, its keyboard row on) | start a logcat recorder for the Motorola into the backup directory; three times: `settle ZD222LMDFV ready`, `journal pin`, the tray's Quit, `wait-down <both>`, `keyboard ZD222LMDFV`, `keyboard 20e9318`, `same3 20e9318`, `same3 ZD222LMDFV`, `journal pin`, `run -- systemctl --user start lanternd`, `reconnect` | `KEYBOARD OK` every time on both; `same3 20e9318` `SAME`; `same3 ZD222LMDFV` `SAME`, or `DIFFERENT` on `default_input_method` alone while `keyboard` says OK (a phone whose recorded default is a pseudo-keyboard may end on his real keyboard: record which, tell him) | unlocks the Motorola once | as D3 |
| **D7** Restore | `suite-state --end`; `restore-flags`; `toml`; `unit`; `choices`; `phone-lock <each> --compare` (lock the Motorola back with the one `KEYCODE_SLEEP` line if D1 found it locked); `keyboard <each>`; `adb-server` | every word the good one | none | none |

"If you stop before the end": stop a running suite as the Plan 5 + 6 sheet says; `journal pin`
until no attempt is in flight; then D7. A `LANTERN KEYBOARD LEFT` at any point is the defect
this plan fixes: keep the logcat file, record the step, and put his keyboard back with
`keyboard <serial> --select-file` only with his word.

- [ ] **Step 4: Write the failing sheet tests** (`FixesSheetTests`, built like
  `Plan8bSheetTests`: the sheet's text between its heading and the next `###`, its command
  lines by the prefix `python3 tools/acc.py --dir ~/lantern-acceptance-fixes `)

```python
def test_the_fixes_sheet_parses_and_orders_its_lines(self):
    # every line parses with acc's own argument parser; every line that restarts or stops
    # lanternd (build.py install, systemctl restart/start, device_test.py, the Quit's
    # wait-down predecessor) has `journal pin` as the acc line before it; D4 has
    # `adb-server --record` before its first restart and `--compare` after its last;
    # D6 has `keyboard ZD222LMDFV` after each `wait-down`; D7's first line is `suite-state --end`
def test_the_fixes_sheet_says_its_rules(self):
    # `adb kill-server` occurs only in D5, and D5's heading holds "Only with Q2 = yes";
    # D1b holds "Only with Q1 = yes"; the sheet never holds `adb reconnect`, `adb start-server`,
    # `reboot`, a keyboard id (no "/." outside acc's own examples) or a raw `journalctl`
```

Each comment line is one assertion (or one loop of assertions) in the test.

- [ ] **Step 5: The rest of the docs**

- `docs/HANDOFF.md`: the title line and a dated block at the top of "Where things stand" (what
  this plan adds, branch, counts as measured by the final gate, S12's row, device acceptance
  pending); "Next" (this sheet, then the pause plan); "Known minor issues": the `(Self-test)`
  entry replaced by one line saying what it was and that Task 1 fixed it; a new line for call
  6 (the fallback can pick a pseudo-keyboard; S12's H4 fields); "Still unverified": lanternd's
  own scoped start on this PC until D5 runs, and row C's wording if it applies; "Layout": the
  two `acc.py` words and `suite-state --end`. The window audio result paragraph ("Defects
  found for a follow-up plan") gets one closing sentence naming this plan.
- `README.md`, after "How lanternd finds adb": a short part "The adb server": started by lanternd in a
  unit of its own when lanternd runs as a systemd service, so `systemctl --user stop|restart
  lanternd` leaves it and other tools' adb sessions running; lanternd's own adb calls cannot
  start a server; without `systemd-run` it falls back and says so in the journal; a user's
  `ADB_SERVER_SOCKET` switches this off; two adb versions on one PC still replace each other's
  server, as adb does, and lanternd's replacement lands in its own unit. Under "What it does
  to your phone", the keyboard's part: after a session Lantern
  checks the phone's keyboard once more (0.5 s) and never leaves its own selected; the limit
  of call 6 in plain words.

- [ ] **Step 6: Run everything**

Run: `python3 -m unittest tools/test_acc.py` → `Ran 201 tests`, `OK` (193 + 6 + 2).
Run: the strace guard, three modes, on `test_acc.py` and `test_device_test.py`: `INJECTED` 0.
Run: the whole gate (`scripts/full-gate.sh <worktree> fixes`): cargo 1146/0/2, JVM 519, suite
348, acc 201, kwin 27, key probe 24, audio leak 13, clippy and fmt clean, goldens unchanged,
fingerprint identical, no orphan daemon.

- [ ] **Step 7: Commit**

```bash
git add tools/acc.py tools/test_acc.py docs/HANDOFF.md README.md
git commit -m "docs(HANDOFF, README): the restart and restore fixes, their run sheet (D0-D7) and acc.py adb-server and keyboard for it"
```

---

## Self-review (done while writing; the executor need not repeat it)

- **Coverage:** defect 1 → Task 3 (code), Task 6 (`adb-server`, D4, D5); defect 2 → Task 4
  (cause), Task 5 (fix), Task 6 (`keyboard`, D6); defect 3 → Task 1; defect 4 → Task 2, D7.
- **Names:** `adb_server::{decide, manage, policy, client_socket, apply, apply_std, scope_argv, ensure}`,
  `Journal.{SETTLE_MS, MAX_KEYBOARD_TRIES}`, `SettingsBackend.settle`, `FakeSettings.{settles,
  onSelect}`, `owed_revokes`, `closing_lines`, `TOOL_VARS` are spelled the same wherever used.
- **Counts:** suite 342 → 345 (Task 1) → 348 (Task 2); acc 191 → 193 (Task 2) → 201 (Task 6);
  cargo 1132 → 1146 (Task 3); JVM 511 → 519 (Task 5). Counted from the test names in this
  file.
- **Not verified by the planner (no device command was allowed):** everything in "Defects as
  verified", 2, marked unverified; that `systemd-run` reaches the user manager from lanternd's
  own unit at boot (the fallback covers it; D4 and D5 show it); the time the Motorola takes to
  hand a keyboard back (S12); what the phone shows when the last resort removes
  `default_input_method` (expected: Android picks a keyboard itself; S12's H3 says whether the
  last resort is ever reached on this phone).
