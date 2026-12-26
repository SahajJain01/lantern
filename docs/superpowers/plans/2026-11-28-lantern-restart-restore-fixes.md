# Lantern Restart and Restore Fixes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Recovery amendment — 2026-12-08 (wins over historical status/process):** PLANNING ONLY now. The first executable milestone is completion/review of these same six W85 tasks from preserved WIP, not a replacement implementation. A DIFFERENT fresh Superpowers execution controller and fresh implementers inherit the supported current workstream model; independent fresh plan verification comes first. No planning author becomes an implementer. No model aliases or configuration changes.
>
> Initial execution is **host-only**: fixtures, pure self-tests and isolated builds after resource/isolation preflight. All device/S12 phases, ADB (including reads/fake-serial invocations), live services, notifications, desktop/private-bus experiments, wallet, VDI, camera and calls remain DEFERRED. No shared restart/hot reload. Historical desk approvals are provenance, not current permission.
>
> **Release boundary:** implementation is not commit/release permission. Freeze reviewed diffs and evidence without staging/committing. Before commit, push, merge, install/deploy or reload, the execution controller must obtain a scoped persistent Needs-you decision naming exact stages (irrelevant stages N/A), candidate, side effects and rollback. No unconditional release command is part of this plan. S12 and candidate-integration gates remain necessary even after approval.
>
> **Later authorized device rule:** never kill/start/reconnect the adb server, reboot or replug a phone outside the individually approved D5 scope; no two lanternd restarts within 60 s. Automate all PC clicks/phone taps; owner handles physical acts only.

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

**Spec:** the accepted specification is this plan's [Defects as verified](#defects-as-verified-28-nov-against-ad92f6f-and-the-pc-as-it-ran), [Decisions for the owner](#decisions-for-the-owner), and [Evidence-gated decision](#evidence-gated-decision-above-task-1-what-task-5-builds), with the recovery amendments here winning over stale status/process. The [settled-scope matrix](../specs/2026-12-08-lantern-settled-scope-and-remainder.md) reconciles the inherited scope and later roadmap, without new product decisions. Source-backed constraints: [HANDOFF](../../HANDOFF.md) “Window audio device acceptance” / “Plan 8b device acceptance” / “Known minor issues”; [protocol](../../protocol.md); [spike results](../../spikes/RESULTS.md); [previous audio plan](2026-11-27-lantern-window-audio.md); [core](../specs/2026-11-07-lantern-design.md), [multi-phone addendum](../specs/2026-11-14-lantern-multi-phone-design.md), [PIN amendments](../specs/2026-11-22-lantern-saved-pin-design.md), [MCP amendments](../specs/2026-11-22-lantern-mcp-design.md), [audio build amendments](../specs/2026-11-27-lantern-window-audio-design.md). Private implementation isolation/rules are supplied with the reviewed execution bundle; do not depend on another profile's installed skill path.

**Spike:** S12, **not run** (the planning workstream was docs only; no device command). It is
Task 4. The host facts for the adb fix are measured (see "Defects as verified", 1).

**Out of scope:** a rule for telling a real keyboard from a pseudo-keyboard when Lantern has to
pick a fallback (S12 collects the facts; its own follow-up); why the Motorola's selected keyboard
moves during a session ("field finding 2" in HANDOFF; S12 notes what it sees); `KillMode` or any
other change to `lanternd.service`; the adb server's own USB behaviour.

## Base, order and numbers

- **Recovery date/base/branch:** 2026-12-08; `e379507434b9baf1e8309e65adc838e94f8f4108`; `plans/w44-restart-restore-recovery`. This is fullest surviving committed W85 WIP, **not approved code**. Main baseline `ad92f6fbdcbdefade4a8b229a3232eedfa492686` stays read-only; it also carries separate installed display-wake edits absent here. The older recovery handoff's “Tasks 2/5 lost” assertion is wrong: both survive in this base. No recovery source import is needed.
- The next controller uses this reviewed docs bundle plus the pinned WIP in a new execution worktree; no reset/whole-tree replacement. Recheck all interfaces after any rebase and record exact source/diff. No stage or commit in planning.
- **Order:** W85 before W87 encoder-pause integration/acceptance. W87 is partial, not unbuilt; preserve its existing combined lane and do not double-import its equivalent side branch. W61 latency has substantial built work, device acceptance pending: recover separately, not reimplement. Its confirmed FAIL invokes speed-first work before feature expansion; no latency verdict is inferred. Plan 8a R7 still decides 8c (pass: docs only; reproduced fail: scoped code; unrun/inconclusive: no speculative mechanism). See settled-scope matrix §§5–7 for W87/W61/R7 dependencies and inherited later questions, none blocking this host milestone.
- **Candidate-integration gate before any install:** review/integrate the separately installed display-wake fix, or obtain explicit owner approval for its absence. Never install a W85-only build silently over it. Close-release/multi-window acceptance is pending; flag its display-lifetime interaction with encoder pause. Main and its private preservation originals are not implementation worktrees.
- **Device items:** no new item, golden, tray row, settings key or protocol change. `ITEMS` has 60 at this base; S12 is reserved (S11 belongs to pause). Reconcile actual item numbers on later integration; old pause reservations are not a current allocation authority. Backup directory for later acceptance: `~/lantern-acceptance-fixes`.
- **Historical expectations only (28 Nov):** original base Cargo 1132 passed/0 failed/2 ignored, combined JVM 511, suite 342, acc 191, KWin 27, key probe 24, audio leak 13; planned totals Cargo 1146/0/2, JVM 519, suite 348, acc 201. No test/build ran in recovery/planning. Execution freshly enumerates discovered cases and records per-binary results/exit statuses; no fixed historical count substitutes for enumeration.
- **Read-only tool discovery:** Python 3, strace and dbus-daemon resolve on current PATH. Cargo/java/javac do not; `$HOME/.cargo/bin/cargo` and the toolchain's `jdk/bin/{java,javac}`, `build-tools/d8`, platform jar and environment file exist. Signing-key existence checked, contents not read. Embedded `host/lantern/assets/{helper.jar,companion.apk}` are absent. `scripts/{full-gate,plan-gate}.sh` are absent. No install or command/version execution was used to infer availability. Use the explicit gate recipe below, not nonexistent scripts; versions, offline resolution, remaining toolchain components and compatibility remain unverified.

## First host milestone: entry and exit gates

Entry: fresh independent plan verifier accepts the source/spec/fixture audit; fresh execution controller records resource ownership and preflight; test harness isolation is source-reviewed before any gate. All host commands below are **future execution commands**, from that task's isolated repo root unless `host/` is specified, under the supplied common rules. `$T` is a short controller-owned scratch directory; `$CARGO` is the read-only-discovered absolute Cargo executable; HOME/XDG/runtime/dead bus/stubs/tripwires and unique build target are set per command, never shared-shell exports. Prepare embedded assets in the coordinated build lane first; build.py must have an explicitly pre-provisioned scratch signing-key path, not create/replace a real key. Missing interpreter/assets/key/offline dependency holds its affected build subgate, not all disjoint review work. No helper/companion build or product self-test occurs in planning.

Exit: all six tasks have reviewed host deliverables (T4 script/offline checks only; T6 tooling/run-sheet docs only), meaningful RED/GREEN or deliberate-break evidence for retained invariants, fresh enumeration, zero leaks and independent spec/code reviews. This is **host-complete, NOT S12-complete, device-accepted, installed, merged or released**. S12 and actual server lifetime/keyboard/display-wake checks remain held. No test filters, historical counts or inherited permission can close those gates.

## Execution ownership and dependency contract

Every writer gets a distinct execution worktree; no concurrent writers share source, build output or Cargo target. Reviewers read pinned source/diff (or a pinned scratch export) and use independent targets. Until commit permission exists, pin the reviewed base plus a frozen patch and hashes rather than inventing a reviewed commit.

| Task | Exclusive owned files (relative to repo) | Depends / output gate |
|---|---|---|
| T1 | `tools/{device_test,test_device_test}.py` | Retain/review environment clearing and pair guard; releases shared Python lane to T2 |
| T2 | `tools/{device_test,test_device_test,acc,test_acc}.py` | T1 clean reviews; owed reporting consumed by T6 |
| T3 | `host/lantern/src/{adb_server,adb_server_tests,adb,adb_tests,lib}.rs`, `host/lantern/src/daemon/mod.rs`, `host/lantern/tests/cli.rs` | Source lane disjoint from T1/T2/T4/T5; embedded assets/build slot precondition |
| T4 | `spikes/s12_ime_restore.py`, `spikes/README.md`, later `docs/spikes/RESULTS.md` | Offline script review/self-tests now; device result deferred, controls T5 acceptance/merge |
| T5 | `android/helper/src/dev/lantern/helper/{Journal,SettingsBackend}.java`, `android/helper/test/dev/lantern/helper/{JournalTest,CleanupTest,SessionTest,ImeSetupTest,JournalStoreTest}.java` | Host work starts provisional 500 independently of S12; acceptance/merge cannot |
| T6 | `tools/{device_test,test_device_test,acc,test_acc}.py`, `docs/HANDOFF.md`, `README.md` | T2 must finish/release all four Python files first; produces suite transition pacing and acceptance sheet; stable T3/T5 interfaces, S12 may remain pending |

Task-pair consistency: T1↔T2 serialize shared suite files; T1↔T6 now share suite files through T6 pacing; T6 waits T2 (and transitively T1); T2↔T6 serialize all four suite/acc files. T3↔T5 source-disjoint, but asset build/copy and heavy gates serialize. T4↔T5 host work independent; measured row joins before acceptance/merge. T3↔T6 and T5↔T6 permit docs drafting only against pinned contracts, then refresh after fixes. All other pairs source-disjoint, subject to shared resource/gate ownership. W87/W61 shared Python/docs/companion integration remains a separate serialized lane.

Maximize safe overlap of source review, pure-task writing and independent read-only reviews; do not equate core per-parent delegation limits with machine capacity or Conduit workstream slots. Full swap and active W40 F4/browser/test lane are known handoff constraints, not a fresh capacity measurement. Before **each** real gate check available RAM/swap/disk/process ownership and coordinate GX/W40. No heavy overlap without fresh headroom; do not investigate/change settings, clean caches/worktrees, or adopt W36 disk changes through a shared restart (user restart pending).

For each task: retain correct recovered code; create ordinary RED→minimal GREEN for genuine gaps; for existing tests use the task's deliberate-break table, one mutation per binding invariant in its isolated execution copy, observe intended failure, restore and touch Rust/Java source before GREEN. No RED has been demonstrated here. Python breaks use `PYTHONDONTWRITEBYTECODE=1` and a pyc-free owned export, uniquely anchored replacements only; never delete another lane's cache. End with independent **SPEC-COMPLIANCE** and **CODE-QUALITY** reviewers, then integrated branch review. Missing historical review logs mean unverified, not approved. Frozen reviewed diff + evidence is a valid task artifact while release approval is withheld.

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
   What the original `ad92f6f` code showed: it did not read the keyboard again after selecting it. The recovered base now contains the Task 5 end check, still unreviewed/unverified.
3. **The self-test defect is narrower than reported (confirmed, cause found).**
   `test_two_phones_refuses_before_changing_anything` fails only when `LANTERN_SERIAL=PHONE_B`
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

No new owner choice is required for the settled W85 host-only milestone. Q1/Q2 below are inherited desk-action choices, not host-scope blockers. Repository recovery records historical P91/P92 responses, but original owner-session provenance was unavailable and those permissions are not current desk authorization. At a later scoped D0 the controller reconciles the exact historical answers and current readiness; neither action is performed now.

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

## Assumed interfaces — existing at `e379507`, refresh after every later rebase

| Interface / exact file | Producer | Consumers / freshness check |
|---|---|---|
| `tools/test_device_test.py`: `_load(env_over=None)` → sealed module; `_seal(mod)`; `patched(mod, **attrs)`; `suite_process()`; `TOOL_VARS` sorted names extracted from source, `_saved_tool_vars` removed before `dt = _load()` and restored at teardown | Existing / T1 | T1/T2: `_load` permits explicit overlays. XDG module setup redirects config/state/data, **not cache**; outer harness supplies cache/runtime/HOME |
| `tools/device_test.py`: `two_phones`; `read_suite_state(path)` → `(dict, None)` or `(None, str)`, missing → `({}, None)`; `owed_revokes(state)` → `list[str]`, strict `False`; `closing_lines(results, path)` → `list[str]`; `suite_state_file()` | Existing / T1/T2 | T2/T6: preserve file-order and summary-last; `restore_permissions()` is hardware-executing, never a host entry point |
| `tools/acc.py`: `suite_state()` → `(None,None)` missing / `(None,why)` bad / `((n,m,revokes),None)`; `cmd_suite_state(a)` reads `a.end`; `cmd_wait_down(a)`; `PROC`, `SUITE_STATE`, `Unknown`, `Refused`, `READ_ONLY` | Existing / T2 | T6: do not replace three-field counts with original two-field assumption; end mode fails only owed/bad state |
| `tools/test_acc.py`: `World(phones=None, up=True, enabled="enabled", tripwire=False)`; `.acc(*argv)` → `(rc, stdout)`, `.quit()`, `.load/save/update/calls`; `phone_state(...)`; `mcp_world(**mcp)`; `Plan8aTests.setUp`, `.assertNoPrivate`; `Plan8bSheetTests`, `plan8b_sheet/steps/lines/argv`, `PREFIX8B` | Existing | T2/T6 use normal unittest module setup, not bare import (tripwire is module-scoped) |
| `host/lantern/src/adb_server.rs`: `Env { exec_pid: Option<OsString>, pid: u32, server_socket: Option<OsString>, server_port: Option<OsString> }`; `Policy::{Unmanaged, Managed { port: u16 }}`; `Ensured::{Unmanaged,Present,Started,StartedInUnit,Failed}`; complete signatures in T3 | Existing / T3 | T3/T6: `manage` initializes global OnceLock only in daemon; tests must not reset it in-process |
| `host/lantern/tests/cli.rs`: `spawn_daemon(dir: &Path,path: &str,home: &Path,adjust: impl FnOnce(&mut Command)) -> StopOnDrop`; `spawn_unit_main` same signature; `daemon_command` → `Command`; `as_unit_main(&Command)` → `Command`; `free_port()` → `u16`; `ServerCase`, `settle_stub`; `scratch_xdg`, `no_bus`, `stub_desktop_tools`, `marker_adb` | Existing / T3 | T3: stub adb/systemd-run, markers, owned non-5037 port; free-port release race must fail safe, never switch to 5037 |
| `android/helper/src/dev/lantern/helper/SettingsBackend.java`: `String get(String ns,String key)`, `void put(String ns,String key,String v)`, `void delete(String ns,String key)`, `void selectIme(String id)`, `void resetIme()`, **`default void settle(long ms)`** | Existing / T5 | T5: six methods, not old five; sleep restores interrupt status; fakes do not sleep |
| `Journal.java`: `public void restore(SettingsBackend s, Consumer<String> log)`; `private static void settleKeyboard(SettingsBackend s, Consumer<String> log, String target)`; `static String nextEnabled(String list,String target,List<String> tried)`; `SETTLE_MS=500L` provisional; `MAX_KEYBOARD_TRIES=3` | Existing / T5 | T4/T5/T6: update measured row/value together before merge; preserve conditional reverse restore and first-failure rethrow |
| `SessionTest.FakeSettings`: `values`, `writes`, `settles: List<Long>`, `onSelect: UnaryOperator<String>`; `JournalTest.two/phone/handBack`; static cases registered in each class `main` | Existing / T5 | T5: use `p/.Pseudo`, `v/.Voice`, `g/.G`, `u/.User`; plain JVM, no JUnit filter assumptions |
| `host/lantern/src/daemon/session.rs`: `pub async fn close(mut self)` waits 3 s for helper after bye, then kills adb client; `Cleanup.apply` retries retained journal | Existing | T5/T6: maximum retries × measured settle may exceed close wait; prove recovery, do not enlarge lifecycle limit without ruling |
| `spikes/s12_ime_restore.py`: `main(argv)`, `selftest()`, `settle_ms(t_ms)`, `suggest_row(runs)`, device phases `baseline/handback/restore/check`; imports `spikes/common.py` | Existing / T4 | T4/T5: `main(['selftest'])` branches before ADB; every serial phase calls `adb devices`, even invalid serial |
| `tools/device_test.py`: **proposed T6** `LANTERND_TRANSITION_GAP_S = 60.0`, `LanterndPacer.__init__(self, *, now: Callable[[], float], sleep: Callable[[float], None])`, `LanterndPacer.call(self, args: tuple[str, ...], invoke: Callable[[], str]) -> str`, module instance `LANTERND_PACER`; existing `systemctl(*args, check_rc=True)` signature/return/error behavior unchanged | **Proposed T6**, after T2 releases serialized suite files | `systemctl` is sole pacing dispatch for manager_env enter/failure/exit, preflight, items 1/7/35 and final cleanup; tests inject per-module fake clock/pacer, never real sleeps. Exact algorithm and tests in T6 |
| `acc.py adb-server [--record|--compare]`, `keyboard <serial> [--select-file <file>]`; `FixesTests`, `FixesSheetTests` | **Proposed T6**, not at base | T6 / later acceptance: exact words/assertions below; no present-tense availability claim |

`PHONE_A` / `PHONE_B` below are neutral documentation fixture labels, not real serials or source-default literals. Do not copy them as current default-value assertions or run them against tools. Later device bindings stay in the private authorized run manifest. Pure tests use their existing module fixture constants; no public personal identifiers are added.

## Global Constraints

- Protocol v1 is untouched: no change under `host/proto`, to `Msg` types or to any golden; no
  change under `android/companion`.
- No new crate, no new Python module outside the standard library, no change to
  `host/lantern/packaging/lanternd.service`.
- No new device item, tray row or settings key; `len(ITEMS)` stays 60.
- Host test isolation is binding (paste `references/host-test-isolation.md` into
  the supplied private `implementer-common.md`): every spawned `lantern` gets scratch XDG dirs, a dead bus and stub
  tools first on `PATH` with asserted markers. New here: a test that makes lanternd manage the
  adb server puts a stub `systemd-run` first on `PATH`, asserts its marker, and sets
  `ANDROID_ADB_SERVER_PORT` to a port the test owns; no test connects to port 5037 or reaches
  the real `systemd-run`. `lantern()` and `spawn_daemon` remove `SYSTEMD_EXEC_PID`,
  `ADB_SERVER_SOCKET` and `ANDROID_ADB_SERVER_PORT` from every child.
- Every Python self-test file touched is run under the strace guard in its three modes after
  the task (the supplied private leak-guard recipe): `INJECTED` 0, and no lanternd SIGTERM.
- Lantern's keyboard is never selected or enabled by a restore, and never becomes a restore
  target; Task 5 changes nothing in `Session.start` or `ImeSetup.changes`.
- The repository is public: no keyboard id or app name of his phones in code, tests, docs or
  spike results. Fixtures use made-up ids (`p/.Pseudo`, `v/.Voice`, `g/.G`). Raw phone reads
  stay in the gitignored `spikes/raw/` and in the backup directory.
- Fingerprint check before and after every full `cargo test` and every tool self-test run, as
  the reference says; the two must be identical.
- If a scoped later commit decision is granted, retain the existing conventional subject families; otherwise task commit/stage/release stages are N/A. No unconditional commit, merge or install.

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

**Recovery verdict / reviewable result:** `74a5bb0` survives. Review/retain rather than recreate T1. Historical self-test reports exist, independent approval does not. Complete only proven gaps; XDG cache/runtime/HOME isolation is supplied by the outer harness and checked, not inferred from the current three-dir module setup. The Step 3 mutation set proves environment clearing, explicit-overlay preservation and same-phone fail-before-side-effect. Finish with four-mode suite evidence (ordinary, seeded pins, and all three guarded modes; modes overlap), exact discovery counts and independent reviews.

**Files:**
- Modify: `tools/test_device_test.py` (module top, `tearDownModule`, three new tests)
- Modify: `tools/device_test.py` (`two_phones.__init__`)

**Interfaces:**
- Produces: `TOOL_VARS` (module constant in the test file: the sorted `LANTERN_*` names
  `tools/device_test.py` reads from `os.environ`, found by scanning its source for
  `os.environ.get("LANTERN_…")` and `os.environ["LANTERN_…"]`).

- [ ] **Step 1: Establish recovered-work baseline**

In the isolated harness described in the private common rules, run `python3 -m unittest tools.test_device_test -k lantern_variables -k pinned_shell -k same_phone_twice`. Expect exit 0 and all selected cases executed on correct retained code; any failure is recorded, not overwritten. The original import-pin failure is historical, not expected RED at this base.

- [ ] **Step 2: Review retained regression assertions / write missing failing cases** (in `DeviceTestSelfTests`)

Use the existing methods in `DeviceTestSelfTests`, retaining these assertions:
- `test_the_tools_lantern_variables_are_taken_out_for_the_whole_module`: expected five source-used names are a subset of `TOOL_VARS`; `[v for v in TOOL_VARS if v in os.environ] == []`; `(dt.OTHER, dt.MANUAL_WAIT) == (None, 3600)`; `_load({"LANTERN_SERIAL": "S9"}).SERIAL == "S9"`. Preserve the source-backed default-SERIAL check without publishing its personal literal here.
- `test_a_pinned_shell_cannot_change_a_selftest`: child unittest exits 0 and reports `Ran 2 tests` when running the two named refusal/environment cases despite seeded pins; all environment values are test fixtures.
- `test_two_phones_refuses_the_same_phone_twice`: with `OTHER=dt.SERIAL`, `dt.two_phones()` raises `dt.Fail`, message contains `two different phones`, and `calls == []`.


- [ ] **Step 3: Prove each retained invariant RED**

Apply one temporary break at a time: omit the module-wide pop → `test_the_tools_lantern_variables_are_taken_out_for_the_whole_module` fails with a seeded source-used pin still present; allow the pin into the child import → `test_a_pinned_shell_cannot_change_a_selftest` fails child status; suppress `_load`'s explicit `env_over` → the `SERIAL == "S9"` assertion fails; remove `OTHER != SERIAL` → `test_two_phones_refuses_the_same_phone_twice` fails the `Fail`/empty-calls assertion. Use the Step 1 filtered command under the guard; expected nonzero from the named assertion, never a real tool hit. Restore each break before GREEN. New uncovered behavior uses normal failing-test-first work.

- [ ] **Step 4: Retain correct work and minimally fix observed gaps**

In `tools/test_device_test.py`, before `dt = _load()`: define `TOOL_VARS` and pop each of them
that is set out of `os.environ` into a module dict; `tearDownModule` puts them back after its
XDG restore. `_load` is unchanged (its `env_over` still applies on top).
In `tools/device_test.py`, `two_phones.__init__`, after the first check:
`check(OTHER != SERIAL, f"two_phones: OTHER is SERIAL ({SERIAL}): --pair needs two different phones (LANTERN_OTHER_SERIAL names the second)")`.

- [ ] **Step 5: Run whole-file normal/pinned and three guard modes**

Run: `TMPDIR="$T" python3 -m unittest tools/test_device_test.py`, then the same with
`LANTERN_SERIAL=PHONE_B LANTERN_OTHER_SERIAL=PHONE_A LANTERN_MANUAL_WAIT=1` in front, then
under the strace guard in its three modes.
Expected: exit 0, `OK`, freshly enumerated complete suite in each mode; `INJECTED` 0. The old 345 was a historical estimate, not a target here.

- [ ] **Step 6: Freeze task evidence and request independent reviews**

Deliver the pinned base + frozen task diff, retained/gap verdict, exact RED/GREEN logs and invariant-mutation table to independent SPEC-COMPLIANCE and CODE-QUALITY reviewers. Fix findings in the owned lane. Stage/commit/merge/install are N/A unless separately scoped Needs-you approval is recorded.

### Task 2: A run that owes a permission revoke says so

**Recovery verdict / reviewable result:** recovered WIP at `e379507` already implements `owed_revokes`, `closing_lines`, three-field `suite_state`, `--end`, and wait-down warnings. Existing test class is `OwedRevokesTests` (suite) and end/wait tests are in `Plan8aTests` (acc). Retain source and strengthened exact-output assertions, review bad/missing state and True-only originals; do not rewrite from scratch. The output strings below are binding; state is never edited to hide debt. End-mode agent records also fail. Expected ordinary mode outputs remain byte-for-byte compatible. Count-only acc output never prints fixture serials/private values.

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

- [ ] **Step 1: Review retained cases and add any missing failing assertions**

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

- [ ] **Step 2: Verify recovered regressions by deliberate breaks**

Run `python3 -m unittest tools.test_device_test -k owed -k closing_lines` and `python3 -m unittest tools.test_acc -k suite_state_end -k wait_down_names` under the isolated harness/guard. For RED independently (a) treat original True as owed → own-grants/True-only assertions fail; (b) suppress OWED lines or put summary first → closing-lines assertion fails; (c) suppress corrupt-state warning → bad-file assertion fails; (d) return 0 for owed revoke/agent record in end mode → exit-code assertion fails; (e) omit wait-down warning → exact second-line assertion fails. Each intended test fails nonzero, no unexpected exec. Restore before GREEN. Missing/error API failures from the original pre-WIP base are not expected here.

- [ ] **Step 3: Retain correct work and minimally fix observed gaps**

`device_test.py`: the two functions (`closing_lines` reads the file with `read_suite_state`);
`main`'s last `print` becomes one `print` per line of
`closing_lines(results, suite_state_file())`. `acc.py`: `cmd_suite_state` keeps its three
existing outputs byte for byte without `--end`; with `--end` it returns the OWED line and 1
when a `False` original or an agent record is left. `cmd_wait_down` prints the second line
only on its `DOWN AND RELEASED` path and only for a readable file with `n` > 0.

- [ ] **Step 4: Run both files and the guard**

Run: `python3 -m unittest tools.test_device_test` → exit 0, `OK`, complete fresh enumeration (348 historical).
Run: `python3 -m unittest tools.test_acc` → exit 0, `OK`, complete fresh enumeration (193 historical).
Both under the strace guard, three modes: `INJECTED` 0.

- [ ] **Step 5: Freeze task evidence and request independent reviews**

Deliver the pinned base + frozen task diff, retained/gap verdict, exact RED/GREEN logs and invariant-mutation table to independent SPEC-COMPLIANCE and CODE-QUALITY reviewers. Fix findings in the owned lane. Stage/commit/merge/install are N/A unless separately scoped Needs-you approval is recorded.

### Task 3: lanternd keeps the adb server out of its own unit

**Recovery verdict / reviewable result:** `9b18bb4` supplies module, four applications, daemon wiring, pure tests and eight CLI regressions. No new module is absent. Repeat review; historical minor concerns are not accepted exemptions. Specifically trace scoped-start timeout followed by fallback (the scope could already have started a server), one warning per failure stretch, and tracker spawning after `Ensured::Failed`. A current-source read shows direct fallback at `adb_server.rs:202` and unconditional tracker spawn after `ensure` at `adb.rs:478`; classify each against the accepted contract and add failing fake regressions if needed. Re-probing after a timeout is an implementation safety refinement to evaluate, not a new confirmed requirement or permission to change policy. A behavior/design change outside the accepted fallback contract goes back to the controller/spec before implementation.

**Preserved-test RED matrix (one temporary mutation per row, restored before GREEN):**

| Binding invariant | Temporary break | Owning assertion/test |
|---|---|---|
| Only daemon unit main is managed; no caller override | Ignore PID equality; separately self-decide from `policy()` without `manage` | `managed_only_as_the_units_main_process`, `outside_a_unit_the_adb_calls_are_unchanged`, `undo_setup_as_a_unit_main_leaves_its_adb_calls_alone`: no scope/address/probe when unmanaged |
| Custom socket honored | Ignore `server_socket` | `his_own_server_socket_is_left_alone`, `his_own_adb_server_socket_is_passed_through`: supplied address unchanged, no scope |
| No client creates in-unit server | Remove one `apply`/`apply_std` (repeat for each of four sites) | `every_adb_spawn_site_applies_the_client_environment`, `every_adb_client_of_a_unit_main_names_the_loopback_server`: every non-start line has loopback address |
| Ensure on every tracker turn | Remove tracker `ensure` | `a_tracker_that_ends_gets_the_server_ensured_again`: at least two starts precede tracking |
| Starter has no remote-client address | Put `ADB_SERVER_SOCKET` on start | `unit_main_starts_the_adb_server_in_a_scope_before_tracking`: start marker address empty, tracker address set |
| Missing/failed scope preserves fallback with bounded warning | Skip direct fallback; separately warn each failure | `a_failed_scope_start_falls_back_and_says_so`: direct start before tracker and warning once. Extend its fake to repeat failures and verify one per stretch, then successful scoped start rearms warnings |
| Existing server untouched / no 5037 | Force start despite listener | `unit_main_with_a_server_listening_starts_none`: R absent, no start line. Keep all CLI ports owned/non-5037; default-port unit assertions are pure only |
| Scope/start timeout is bounded; no unintended second start if server already listens | Make timeout unbounded / bypass a reviewed re-probe if one is required | **Proposed** `scope_timeout_is_bounded_and_fallback_is_safe`: fake starter/owned listener, watchdog sees bounded completion, no real tools; pin approved fallback behavior before coding |

Run pure unit tests with `--lib adb_server`; source-count tripwire additionally with `--lib every_adb_spawn_site_applies_the_client_environment`; run the entire isolated `--test cli` to avoid missing `outside_a_unit`, tracker and socket filters. New pure helper signatures, if needed, must be recorded with producer/consumer before changing them; no new public API is required by this plan.

**Files:**
- Review/complete existing: `host/lantern/src/adb_server.rs`, `host/lantern/src/adb_server_tests.rs`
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

- [ ] **Step 1: Review retained pure-unit assertions / add missing failing cases**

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

- [ ] **Step 2: Review retained isolated daemon tests / add missing failing cases** (`host/lantern/tests/cli.rs`)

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

- [ ] **Step 3: Verify preserved tests RED with the T3 invariant table**

After isolated asset/toolchain preparation, from `host/`: `$CARGO test --offline -p lantern --lib adb_server` and `$CARGO test --offline -p lantern --test cli`. Expected correct baseline: exit 0, selected cases discovered, no real executable/5037/bus. For RED apply each T3 mutation below separately and run its named test; require nonzero at the intended assertion, restore/touch before GREEN. Existing modules must not be removed to manufacture a missing-module failure.

- [ ] **Step 4: Complete only proven gaps in retained `adb_server.rs`, `adb.rs`, `daemon::run()` and `lib.rs` wiring**

`manage` logs once at info when managed: `adb server: managed port=<port>`. The module's
doc comment states the three measured facts from "Defects as verified", 1.

- [ ] **Step 5: Run the tests, the whole workspace, clippy and fmt**

Run: `$CARGO test --workspace --offline --no-fail-fast`
Expected: all discovered binaries reported, 0 failed, ignored cases explained; compare fresh enumeration (historical expectation 1146/0/2).
Run: `$CARGO clippy --workspace --offline --all-targets -- -D warnings` then `$CARGO fmt --check` → clean.
Run each of the eight new `cli.rs` tests 20 times in a loop: 20 of 20.
Additional original mutation reminders (the recovery matrix above is binding), each caught and restored (`touch` the file
after restoring): drop `ensure` from the tracker loop; drop one `apply`; make `decide` ignore
`pid`; put `ADB_SERVER_SOCKET` on the start command; skip the fallback; let `policy()` decide
by itself without `manage`.

- [ ] **Step 6: Freeze task evidence and request independent reviews**

Deliver the pinned base + frozen task diff, retained/gap verdict, exact RED/GREEN logs and invariant-mutation table to independent SPEC-COMPLIANCE and CODE-QUALITY reviewers. Fix findings in the owned lane. Stage/commit/merge/install are N/A unless separately scoped Needs-you approval is recorded.

### Task 4: Spike S12: what the Motorola does with a selected keyboard (phone step)

**Recovery verdict / host deliverable:** script/README survive `309b62b`; no S12 result exists. Review/complete this artifact, not a second spike. Pure `main(['selftest'])` is the only current offline dispatch. Imports resolve `common.ADB` to a home path, so a sealed exec guard remains mandatory even for selftest. Do not assume fake serial means offline.

- [ ] Extend existing `selftest()` with sealed fake-I/O cases (no new device command), plus ordinary RED for safety gaps: `main(['selftest'])` returns 0 with zero subprocess calls; a refused handback guard records `writes == []`; a runtime exception or termination during H1/H2 attempts test-screen disable and all baseline restores even if one cleanup fails; restore/readback failure yields non-success and cannot suggest an acceptance row. Assert raw fixture keyboard ids are absent from captured stdout/stderr. Proposed named selftest groups: `selftest_no_io`, `selftest_refusal_no_write`, `selftest_cleanup_failure_paths`, `selftest_no_private_output`; register/call them in `selftest()` (or equivalently labelled existing `eq` groups), not an uncalled function. Exact fake helper signatures remain local to this task and are recorded before extraction.
- [ ] Prove RED one break per invariant: bypass guard → writes-not-empty; skip screen cleanup or a baseline-key restore → missing cleanup-call assertion; force success after restore failure → exit/status assertion; print fixture id → privacy assertion. Run `python3 spikes/s12_ime_restore.py selftest` with subprocess/exec sealed; each intended failure is nonzero; restore before GREEN. This extends beyond the current pure parser tests because those alone do not prove cleanup safety.
- [ ] Review signal/exception cleanup independently before any device phase. Current `handback` catches `Stop` and may still return success after failed restore; its `finally` ignores SIGINT but does not by itself establish SIGTERM recovery. Keep these as unresolved safety findings until the proposed fake tests pin/fix them, never approve a live run on the current script alone. Do not claim SIGKILL can run a finally: retain an explicit recovery manifest/restore procedure, no automatic retry of hardware work.

The companion's 5 s IME watchdog confounds hand-back timing; record both time since initial Lantern select and time since target select. Unavailable/locked/live-session/unknown focus state means refuse, not guess. Future H1/H2 (five each), conditional H3, H4, baseline/history/default/enabled restore, private raw artifacts and S12 decision table remain unchanged. Device-result recording and row application are DEFERRED to authorized acceptance; host script completion is not S12 completion.

Host script review/self-tests only in the first milestone. Device phases run only after fresh explicit desk/resource/scope authorization (D0 and D2), not merely because the phone looks free. It needs no product code. Phone rules as
in every spike brief (`lantern-development` skill, "Spike any new phone-side interaction"):
the operator's shared-phone gate before each phase, passive reads only while the phone is
locked or in use, originals recorded before the first change, a before/after table, nothing
left behind, no reboot, no sleep key, lanternd and `lantern status` left as found.

**Files:**
- Review/complete existing: `spikes/s12_ime_restore.py`
- Modify: `docs/spikes/RESULTS.md` (a section "S12 Keyboard restore on the Motorola
  (<date>)"), `spikes/README.md` (one line)

**Interfaces:**
- Produces: `python3 spikes/s12_ime_restore.py <serial> baseline|handback|restore|check`; raw
  reads under `spikes/raw/s12_<serial>_<ns>/` (gitignored); the outcome row (A, B, C or D) and
  the largest hand-back time T for the table above Task 1.

- [ ] **Step 1: Review/complete the preserved script against these requirements**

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

Run later under the sealed subprocess/exec guard: `python3 spikes/s12_ime_restore.py selftest`. Expected exit 0 and `selftest: <freshly counted checks> checks OK`; no subprocess calls. **Never use a fake-serial baseline as a dry run:** every serial phase invokes real `adb devices` before refusal. Add sealed safety cases specified in the T4 recovery block, not a real device dry run.

- [ ] **Step 3: Run it on the Motorola** (DEFERRED; fresh scoped desk authorization required)

`baseline`, `handback`, `check`. Expected: `check` prints every row `same`; `adb devices`,
`lsusb` and `lantern status` as before.

- [ ] **Step 4: Record and rule**

RESULTS.md gets the counts per case (runs, runs that read Lantern's after the select, smallest
and largest first time, end kinds, H3 held or not, H4's field names) and the row. No keyboard
id. The controller writes the row and `SETTLE_MS` into the ledger.

- [ ] **Step 5: Freeze task evidence and request independent reviews**

Deliver the pinned base + frozen task diff, retained/gap verdict, exact RED/GREEN logs and invariant-mutation table to independent SPEC-COMPLIANCE and CODE-QUALITY reviewers. Fix findings in the owned lane. Stage/commit/merge/install are N/A unless separately scoped Needs-you approval is recorded.

### Task 5: A restore never ends with Lantern's keyboard selected

**Recovery verdict / host deliverable:** the keyboard-end-check and eight recovered regression cases survive `e379507` (explicitly unfinished/untested/unreviewed). Review/retain correct work. `SettingsBackend.settle` and fake overrides already exist. Host-only work may use `SETTLE_MS=500` without waiting for S12. **No merge** before S12 is run, its measured A/B/C row applied and reviewed, or row D owner decision built (original evidence table and settled matrix §4). T1/T2/T3/T6 host work does not wait on S12.

| Binding invariant | Temporary RED break | Owning exact case/assertion |
|---|---|---|
| Recheck selected IME after restore | Omit `settleKeyboard` | `handedBackKeyboardIsSelectedAgain`: final `p/.Pseudo`, third write repeats select, two settles |
| Bounded list-order retries, no Lantern/target/tried candidate | Fail to exclude target/tried/Lantern in `nextEnabled` (separate mutations) | `aKeyboardThatNeverTakesFallsBackInListOrder`, `noKeyboardHoldingEndsWithNoneSelected`; add **proposed** `nextEnabledSkipsLanternTargetAndTried`: list `ID + ":p/.Pseudo:v/.Voice;7:g/.G"`, target `p/.Pseudo`, tried `[v/.Voice]` → `g/.G`; all excluded → null |
| Final delete, never reset enabled-list defaults | Replace final delete with `resetIme` | `noKeyboardHoldingEndsWithNoneSelected`: exact five writes, no reset, default absent and enabled list preserved |
| Persistent selected Lantern causes throw / journal retained | Drop final throw | `stillLanternAfterEverythingThrows`: `IllegalStateException`, enabled list restored; `CleanupTest` must additionally assert store not cleared on persistent failure (add failing case if missing) |
| No extra delay/selection when user changed keyboard or no keyboard touched | Settle unconditionally | `noSettleWithoutAKeyboardChange`: empty settles, no selects for `u/.User` |
| Interrupted restore can finish via Cleanup | Bypass recovery select/check in one path | `aSecondRestoreAfterAnInterruptedOneFinishes`, `cleanupSelectsAgainAfterAHandBack`: final non-Lantern, successful cleanup clears store; failed cleanup retains it |
| Interrupt status preserved; fake never sleeps | Swallow interrupted status / make fake sleep | **Proposed** `settlePreservesInterruptStatus` in `SessionTest`: pre-interrupt current thread, call default settle via no-sleep-on-interruption backend, assert flag remains then clear it in finally; fake `settle(500)` records `[500L]` without writes or wall-clock wait |

`MAX_KEYBOARD_TRIES=3` permits an initial settle plus up to three post-select settles; the old “0.5 s at each end” is the normal path, **not the worst-case bound**. At the S12-selected value trace total selects/settles plus existing 3 s host close limit and Cleanup retry. Do not enlarge close timeout or rewrite restoration ordering without controller/spec ruling. Tests/fakes must remain deterministic, no timing sleeps. Existing `ImeSetupTest`/`JournalStoreTest` overrides are in the task ownership list.

**Files:**
- Modify: `android/helper/src/dev/lantern/helper/SettingsBackend.java`,
  `android/helper/src/dev/lantern/helper/Journal.java`
- Test: `android/helper/test/dev/lantern/helper/JournalTest.java`, `CleanupTest.java`,
  `SessionTest.java` (fake, proposed interrupt regression and main registration), `ImeSetupTest.java`, `JournalStoreTest.java` (no-sleep fake overrides)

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

The preserved end check runs once per `restore`,
after the last entry and after `resetIme`, and only when this restore selected or deleted the
keyboard; `target` is what it selected (`null` when it deleted the key):

Exact current signature: `private static void settleKeyboard(SettingsBackend s, Consumer<String> log, String target)` in `Journal.java`; retain/review its existing algorithm instead of pasting a second body. Settle/read; while Lantern selected, select target once, then `nextEnabled` excluding Lantern/target/tried in list order, at most `MAX_KEYBOARD_TRIES=3` selects, settling after each. If no candidate holds, delete `secure/default_input_method` (never reset enabled list); re-read and throw `IllegalStateException("the Lantern keyboard is still selected after the restore")` if still Lantern. This check's exception joins the restore's first-failure rule after every entry has been attempted.


`nextEnabled(list, target, tried)`: the component of the first entry of `list` that is not
Lantern's, not `target` and not in `tried`; `null` when there is none. The last resort is the
delete alone, never `ime reset`: with other keyboards enabled, `ime reset` would also put his
enabled list back to the system's defaults (as `resetIme`'s own comment says). The throw joins the
restore's "first failure is rethrown after the last entry" rule, so the journal is kept and
`Cleanup` tries again.

- [ ] **Step 1: Review retained cases and add any missing failing assertions**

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

- [ ] **Step 2: Verify preserved Java invariants RED**

Run `python3 tools/build.py helper` only inside the prepared isolated build lane (toolchain/key preflight below). It runs plain-main JVM tests. Mutate each T5 invariant below separately; expect a nonzero builder exit and the named `FAIL JournalTest.…` or `FAIL CleanupTest.…`, not a compile/dependency failure. The fake fields/settle method already exist. Restore/touch before GREEN. Genuinely new cases are registered in `main` before the minimal fix.

- [ ] **Step 3: Retain correct work and minimally fix observed gaps**

`SettingsBackend.settle`; in `Journal.restore` remember whether the keyboard entry took the
restore branch and its target, and call `settleKeyboard` last (before the rethrow of the first
failure; its own throw counts as a failure when there is none). Every other test backend that
reaches a keyboard restore (`ImeSetupTest`, `JournalStoreTest`) overrides `settle` to do
nothing, so no test sleeps.

- [ ] **Step 4: Run the helper build and its tests**

Run: `python3 tools/build.py helper`
Expected: builder exit 0; no `FAIL`; every registered plain-main case runs. Combined JVM 519 is historical, not a fresh measured result. The
existing `JournalTest` and `SessionTest` cases pass unchanged (their `writes` lists do not
contain settles). No build-time increase is claimed here; measure only in a later coordinated build lane, separate JVM fake runtime from toolchain wall time.
Deliberate breaks, each caught and restored: drop the `settleKeyboard` call
(`handedBackKeyboardIsSelectedAgain`); let `nextEnabled` skip nothing that was tried
(`noKeyboardHoldingEndsWithNoneSelected`); drop the final throw
(`stillLanternAfterEverythingThrows`); settle also when nothing was selected
(`noSettleWithoutAKeyboardChange`).

- [ ] **Step 5: Rebuild the embedded jar and run the host tests that load it**

Run: `python3 tools/build.py helper`, then from `host/`, `$CARGO test --workspace --offline --no-fail-fast`
Expected: zero failed, actual discovered totals recorded (1146/0/2 historical); embedded helper asset/hash agrees with the reviewed build. Do not regenerate protocol goldens.

- [ ] **Step 6: Freeze task evidence and request independent reviews**

Deliver the pinned base + frozen task diff, retained/gap verdict, exact RED/GREEN logs and invariant-mutation table to independent SPEC-COMPLIANCE and CODE-QUALITY reviewers. Fix findings in the owned lane. Stage/commit/merge/install are N/A unless separately scoped Needs-you approval is recorded.

### Task 6: The run sheet, its two words, and the docs

**Recovery verdict / reviewable host deliverable:** acceptance-command and sheet coverage is not established; T2's `suite-state --end` is present but is not completion of T6. Add missing `adb-server` / `keyboard` paths, the explicitly owned suite transition-pacing helper and their tests, then the run-sheet/docs against final pinned T2/T3/T5. `FixesTests` / `FixesSheetTests` are proposed, not existing.

**RED/GREEN:** ordinary failing-first tests use `python3 -m unittest tools.test_acc -k FixesTests` and separately `python3 -m unittest tools.test_acc -k FixesSheetTests` in normal module setup under the guard. New subcommands initially fail parser/expected result assertions; an empty selected suite is a gate failure, not PASS. After minimal implementation every named assertion below passes. Step 2 is separate RED, implementation and GREEN actions in the ledger, never a combined unobserved run.

For any implementation already present when execution starts, prove one deliberate break per safety invariant: cgroup/PID-start-time identification → `test_adb_server_record_and_compare` (PID reuse differs); ignore >1/unreadable server → `test_adb_server_never_guesses`; treat live phone as released / allow Lantern/outside-dir target → `test_keyboard_select_file_refuses_and_selects` (zero write calls); leak fixture keyboard id → `test_keyboard_says_when_lanterns_is_left` / `assertNoPrivate`; reorder permission restore behind service start → sheet order regression. Restore before GREEN. Process reads use the fake `PROC` tree and `World`, never real /proc/service/device fixtures.

**Sheet recovery amendments (binding over shorthand table below):**
- D0 is a fresh persistent scope/readiness decision, not inferred P91/P92. Physical actions only for owner; every click/tap automated. Explicitly list all windows closed by restarts, phone unlock/permission/replug costs, resource holds, candidate rollback and stages approved.
- D2 remains S12 acceptance/merge gate, not initial host work. Apply/review its row and any value change in the isolated candidate before proceeding; no automatic follow-up commit.
- D3 is blocked until display-wake integration review (or explicit absence approval), integrated fresh gates and distinct install authorization. Its close-release/multi-window checks remain pending; never silently replace the installed fix.
- **D4 HELD:** the bundled `--only 1 7 35` is not runnable until T6's `LanterndPacer` is implemented and independently reviewed with fake-clock evidence covering manager_env fast success, enter failure, exit cleanup, preflight, items 1/7 and final cleanup. Outer sleeps cannot pace internal restarts. Preserve all three purposes (fresh-session start, unit-wide TERM/release, early-boot PATH lookup) and require three actually executed PASS results; no silent skip or spacing relaxation. Suite process first transition waits a fresh 60 s quiet interval; outer starts/restarts/stops/kill operations also retain 60 s minimum and resource/PIN gates. No other actor may transition the service during this exclusive later acceptance lane; unexpected automatic/external transitions stop the run for attribution rather than claim the helper governs them.
- **D7 phase A — down/released/debt/observations:** final Quit, `wait-down <both>`; only then separately authorized `run -- python3 tools/device_test.py --restore-permissions`, then `suite-state --end` exit 0; while still down run `keyboard <each>` (must be `KEYBOARD OK`, never `NOT COMPARED`) and `same3 <each>` with D6's explicit default-only exception recorded. Run `phone-lock <each> --compare` and any authorized lock restoration while released, then compare again before reconnect. Debt, release, UNKNOWN or comparison failure holds restoration/acceptance for diagnosis; never edit/delete debt records or restart before payment/readback succeeds.
- **D7 phase B — recorded-state branch:** read the existing `unit_recorded()["active"]` in `unit.txt` from D1 `record-pc`, never infer from current status. If exactly `active`: after phase A, enforce spacing plus fresh shared-phone `wait-free` gate and fresh `journal pin` immediately before `run -- systemctl --user start lanternd`; require `unit` SAME before proceeding. Then gate/pin `reconnect` (only originally-live phones may be connected by its existing contract), then gate/pin `restore-flags` while daemon running, then `choices`, `toml`, `unit`, `adb-server`. Both reconnect/restore-flags can start sessions, so re-run the shared-phone and PIN-attempt gates before each, not once per phase; protect enabled state too, do not enable/disable service. `NOT COMPARED` after reconnect never replaces phase A keyboard/settings evidence.
- If D1 `unit.txt` says `inactive`: **stay down** after phase A; `start`, `reconnect`, and running-only `restore-flags` are N/A. Run `flags` against D1 per-phone recorded flags, `choices`, `toml`, `unit`, `adb-server`; require unit active/enabled as found and exact on/off/live comparison, no hidden phone-setting writes. Existing `choices` can compare flags while down; `restore-flags` cannot (returns UNKNOWN/2) and must not be modified to fake success. If recorded flags differ, report precise mismatch/HELD without starting solely to fix them or editing records; obtaining a separately scoped recovery action is not a passing acceptance path. Any initial active value other than known active/inactive, missing/corrupt record, gate timeout, start/compare failure or less-connected reconnect result is HELD, no fall-through to a success report.
- No device step executes in initial host milestone. Docs retain “pending”; S12 not run and D5 skip stay explicit. Prior stable audio/PIN acceptance and pending R7/8c remain untouched. Reconcile dirty newer main HANDOFF before later integration; do not overwrite its field notes with base-era status.

**Files:**
- Modify: `tools/acc.py` (`adb-server`, `keyboard`), `tools/test_acc.py`; `tools/device_test.py` (T6 pacing producer/dispatch), `tools/test_device_test.py` (fake clock, sequence regressions and no-sleep fixture injection). T2 finishes first; all four files share one serialized writer lane.
- Modify: `docs/HANDOFF.md`, `README.md`

**Interfaces:**
- Consumes: Task 3's log lines and behaviour, Task 5's behaviour and `SETTLE_MS`, Task 2's
  `suite-state --end`, S12's row. Existing `acc.unit_recorded() -> dict` (`active`/`enabled`), `cmd_reconnect(a) -> int`, `cmd_restore_flags(a) -> int` (running only), `cmd_choices(a) -> int` and `World.acc(*argv) -> (rc, stdout)` are reused unchanged; `manager_env.__enter__/__exit__`, `preflight(audio=False)`, `final_cleanup(items, previous, running=False)` and `Suite.session_starts_on_plug/daemon_kill_restores_phone/adb_found_without_path` consume the paced systemctl dispatcher.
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

**T6-produced transition-pacing contract (new, no production change now):**

- In `tools/device_test.py`, `LANTERND_TRANSITION_GAP_S: float = 60.0`; `LanterndPacer.__init__(self, *, now: Callable[[], float], sleep: Callable[[float], None])`; `call(self, args: tuple[str, ...], invoke: Callable[[], str]) -> str`. `args` is the existing `systemctl` argument tuple without executable/`--user`; `invoke` performs exactly the former sh call, forwarding `check_rc` unchanged. `systemctl(*args, check_rc=True)` returns `LANTERND_PACER.call(tuple(args), lambda: sh("systemctl", "--user", *args, timeout=60, check_rc=check_rc))`. No caller API changes, bypass flag, env override, gap parameter or new CLI required.
- Pace only when `args[0]` is `start`, `restart`, `stop` or `kill` and `UNIT` is an exact target token; all queries/environment updates and other units pass through unchanged without waiting or advancing the transition clock. Inspect/audit all D4 call paths for direct sh/subprocess service transitions; route them through existing `systemctl`, not an additional competing wrapper.
- State is per suite process, one instance `LANTERND_PACER = LanterndPacer(now=time.monotonic, sleep=time.sleep)`. On construction set next-eligible time to now()+60. Under one per-instance lock, wait in a rechecking loop until now() >= next-eligible; immediately **before invoke** reserve next-eligible = now()+60, then invoke exactly once. Every attempted transition consumes a slot even if invoke raises `Fail`, times out, returns a failing result with check_rc=False, or is killed after taking effect. Never reset pacing state in manager_env error/exit/preflight/final cleanup; never retry an interrupted sleep by executing early. If wait raises before invoke, no command executes and existing cleanup sees the same pacer/deadline. This conservatively spaces all controlled stop/start/kill transitions as well as explicit restarts.
- Keep manager_env's existing exception restoration and independently guarded cleanup steps; pacing must not bypass them, swallow errors or turn a failed item into PASS. After a long gate wait, perform already-required live readiness/shared-phone/PIN checks immediately before the authorized outer action; an intervening external transition invalidates exclusive acceptance timing and holds the run.
- In `tools/test_device_test.py`, proposed `FakeLanterndClock` has `now(self) -> float` and `sleep(self, seconds: float) -> None` that advances only its private counter/records calls. `_load` injects a **fresh per-loaded-module** `mod.LANTERND_PACER = mod.LanterndPacer(now=clock.now, sleep=clock.sleep)` before any test exec; keep normal `setUpModule`/seal/tripwire. No test may reach real `time.sleep` through pacing. Do not patch a globally shared clock used by unrelated timeout logic. Tests exercising actual wiring patch `dt.sh`, not `dt.systemctl` or the pacing dispatch, and record fake attempt timestamps/argv.

- [ ] **Step 0a: Define pacing regressions, then run RED (before implementation)**

New `LanterndPacingTests` in `tools/test_device_test.py`, exact proposed methods/assertions:

| Test | Fake-only regression assertions |
|---|---|
| `test_first_transition_and_fast_success_are_spaced` | Clock starts 0; sequence `restart UNIT`, immediate `restart UNIT`, `start UNIT` invokes at `[60.0,120.0,180.0]`; queries/env updates leave slot unchanged; every adjacent transition delta >=60; markers prove sh dispatch, no real sleep/tool |
| `test_failed_attempt_consumes_slot_and_cleanup_stays_paced` | First restart fake records 60 then raises `dt.Fail`; cleanup restart invokes at 120, not 60; repeat for check_rc=False failure and timeout exception. Original exception/result semantics preserved, no swallowed failures |
| `test_manager_env_fast_success_and_enter_failure_cleanup_are_paced` | Exercise actual `manager_env.__enter__/__exit__` with fake env/sh: fast body yields enter/exit attempts `[60,120]`; enter restart records then raises, `__enter__` calls restoration/exit restart >=120; saved environment put back/unset even on failure, original exception propagated |
| `test_manager_env_exit_cleanup_failure_keeps_spacing` | Successful enter at60, one fake env-restore step fails; remaining saved names still attempted and exit restart >=120 via cleanup guards. If restart fails, subsequent final-cleanup restart >=180; no reset/bypass due exception |
| `test_d4_preflight_items_and_final_cleanup_share_one_pacer` | Exercise actual preflight, `Suite.session_starts_on_plug`, default-TERM `Suite.daemon_kill_restores_phone`, `Suite.adb_found_without_path`, and final_cleanup using sealed fake readiness/journal/phone/env facts. Record every start/restart/stop/kill via actual systemctl dispatch; all adjacent times >=60, first >=60, manager_env's two restarts included; main-finally cleanup still runs after an injected item35/body/preflight failure; all environment originals restored. Assertions identify all three item methods executed, not a handwritten transition list standing in for them |
| `test_interrupted_wait_never_executes_early` | Inject sleep exception before deadline and an early-return sleep followed by normal advance; interrupted attempt invokes zero commands, recovery honors same eligibility; early-return case rechecks clock and never invokes before deadline |
| `test_all_d4_transitions_use_the_pacing_dispatch` | Source/AST audit plus fake traces: no direct sh/subprocess systemctl transition bypass in preflight/read_baseline/items1,7/manager_env/item35/final_cleanup; unrelated unit/query calls preserve original behavior and no waits. Replacing one call with direct sh must fail this test |

Run future `python3 -m unittest tools.test_device_test -k LanterndPacingTests` in the sealed harness; before implementation expect nonzero at missing helper/assertion, **seven named cases discovered** (zero selected is failure). For later retained code, deliberately bypass the pacer, reset deadline after failure, and bypass one cleanup path separately: each owning named case must fail; restore before GREEN.

- [ ] **Step 0b: Implement only the pacing contract and run GREEN**

Implement the exact class/instance/dispatch and no-sleep fixture injection above, preserving existing systemctl/manager_env/preflight/final-cleanup behavior. Run the same seven-case command → exit0, seven cases, no real sleeps, expected fake markers and zero unexpected execs; run full suite/three guard modes later. D4 stays HELD until independent SPEC-COMPLIANCE/CODE-QUALITY review and this evidence; “plan specifies helper” does not release it.

- [ ] **Step 1: Write the failing tool tests** (`tools/test_acc.py`, a new class `FixesTests`
  with `setUp = Plan8aTests.setUp` and `assertNoPrivate = Plan8aTests.assertNoPrivate`; a scratch `/proc` tree patched in as `acc.PROC`, as the
  `lanternd_pids` tests do)

| Test | Asserts |
|---|---|
| `test_adb_server_says_inside_outside_or_none` | a server whose cgroup ends `/app.slice/run-p1-i2.scope` → exit 0 and `OUTSIDE LANTERND'S UNIT (pid 77, run-p1-i2.scope)`; ending `/app.slice/lanternd.service` → exit 1 and `INSIDE LANTERND'S UNIT (pid 77)`; none → exit 1, `NO ADB SERVER` |
| `test_adb_server_never_guesses` | two servers, or a cgroup file that cannot be read → exit 2 and `UNKNOWN`; a process named `adb` without `fork-server` is not a server |
| `test_adb_server_record_and_compare` | `--record`, then `--compare` → `SAME ADB SERVER (pid 77)`; another pid, or the same pid with another start time → exit 1, `DIFFERENT ADB SERVER`; `--compare` with no record → `REFUSED` |
| `test_keyboard_says_when_lanterns_is_left` | the four states (neither, selected, enabled, both) give the four lines and exit codes; a live session → `NOT COMPARED`; no keyboard id in any output (`assertNoPrivate`) |
| `test_keyboard_is_unknown_when_the_phone_cannot_be_read` | the phone not attached → exit 2, `UNKNOWN` |
| `test_keyboard_select_file_refuses_and_selects` | refuses (nothing sent to the phone) for a live session, an id not in the enabled list, Lantern's id, and a file outside the backup directory; a good id → the phone's default is that id and the line is `SELECTED`; a phone that does not keep it → `NOT HELD`, exit 1 |

- [ ] **Step 2a: Run RED**

Run `python3 -m unittest tools.test_acc -k FixesTests`; expect nonzero at the missing parser/result assertions and six named cases executed, never a real executable hit.

- [ ] **Step 2b: Implement the two result-word commands**

Add parser/READ_ONLY dispatch and `cmd_adb_server(a) -> int`, `cmd_keyboard(a) -> int` in `tools/acc.py`, using existing `Unknown`/`Refused`, `PROC`, `read3`, `released` and backup-directory safeguards; exact output and exit codes are the Interfaces/table contract. Keep process decoding and selection helpers local (record signatures in task report); no neighboring task consumes them.

- [ ] **Step 2c: Run GREEN**

Run `python3 -m unittest tools.test_acc -k FixesTests`; expect exit 0 with all six cases executed and meaningful fake markers/tripwire checks.

- [ ] **Step 2d: Define sheet/sequence tests and observe RED before writing the sheet**

New `FixesSheetTests` in `tools/test_acc.py`, normal module setup/tripwire and `World` contexts; use actual parsed sheet command lines/branches with existing `Plan8bSheetTests` parser pattern, not a hard-coded happy-path command list independent of the sheet. Add a local test-only runner `run_fixes_d7(world: World) -> list[tuple[tuple[str, ...], int, str]]` that parses D7's command blocks, branches **from recorded unit.txt**, executes those commands with `world.acc`, simulates tray Quit through `world.quit()`, and stops on any unexpected nonzero/refusal. It must not replace production restore_flags/reconnect/choices with lambdas returning success. Extend only fake World doors for proposed keyboard/server commands/permission restore as needed; they update/check fake state and log calls. Required HANDOFF D7 headings are `D7A. Released debt and observations`, `D7B-active. Restore recorded active state`, `D7B-inactive. Preserve recorded inactive state`; commands remain one per fenced-sh line. The test runner executes D7A then chooses exactly one D7B block by JSON `world.dir / "unit.txt"` `["active"]`; unknown/missing/corrupt means held, no B block. Instrument each command with fake up/session flags before/after. `wait-free` uses actual `cmd_wait_free` with fake busy facts/clock and **patched existing `acc.exec_command(argv)`** that records a marker and invokes only a validated nested `world.acc` command in-process; never call real os.exec or subprocess. Fake `journal pin` retains assertions/attempt gates and records a marker. Do not stub whole restore/reconnect/choices/phase runner as a successful result.

| Proposed exact test | Assertions required before sheet implementation |
|---|---|
| `test_the_fixes_sheet_parses_and_orders_its_lines` | All executable acc lines parse; gates precede service/session operations; D7 phase A order is down→restore-permissions→clean --end→released keyboard/same3/lock observations→recorded-state branch. Released outputs must say KEYBOARD OK/SAME (D6 explicitly documented default-only exception is not blanket success). No later NOT COMPARED replaces them |
| `test_the_fixes_sheet_says_its_rules` | D5-only approved kill-server, no reconnect/start-server/reboot; fresh D0/release/display-wake/S12 holds, 60s and D4 HELD/helper+seven regression prerequisite present; all three items1/7/35 remain required, no skip credited as PASS |
| `test_fixes_d7_restores_originally_active_world` | Record-pc/phones in `World(up=True)` with one originally-live and one originally-off attached fixture, then simulated run/debt+Quit; execute parsed D7. Fake permission revoke is called only when up=False and no session; --end debt clears; keyboard/same3 comparisons occur while up=False and before first start. Then exactly one gated start, reconnect, running restore-flags and choices; each actual acc result is checked; final up=True, enabled unchanged, per-phone off/live/ready state as recorded, no private values; fresh shared-phone+PIN markers before each start/reconnect/restore-flags |
| `test_fixes_d7_preserves_originally_down_world` | Record `World(up=False)` with already-released attached waiting/off fixtures and non-live flags; simulate candidate phase ending down with those flags, debt present. Execute parsed D7; revoke/end/keyboard/same3 all while down; no start/reconnect/restore-flags calls, up=False throughout D7, choices/toml/unit succeed against original records. Subcase flag drift returns explicit mismatch/HELD, never auto-start/record edit; subcase corrupt/unknown unit or failed debt restore stops before any session action |
| `test_fixes_d4_is_held_without_internal_pacing_evidence` | Sheet requires both pacing review and seven fake-clock tests before enabling bundled invocation; removing that prerequisite or any of item1/7/35 fails. Test-only readiness marker absent → runner invokes no bundle and labels HELD, not 3/3 PASS. This does not pretend to execute the real suite inside World; seven suite-path tests prove timing separately |

Run future `python3 -m unittest tools.test_acc -k FixesSheetTests` before writing HANDOFF sheet: expect nonzero missing-section/order/sequence assertions, **five named cases discovered/executed**; absent section must cause failure, not skip. Then Step3 writes sheet and Step4 repeats this exact command for GREEN. For already-present sheet, mutations (move start before payment; omit conditional start; reconnect original-down; omit D4 hold) independently fail named regressions, restored before GREEN.

- [ ] **Step 3: Write the run sheet into `docs/HANDOFF.md` only after Step2d RED**

A new section "### Restart and restore fixes device acceptance (pending)" above the window
audio one. It follows the Plan 8b sheet's rules (one command per line; result words; the
Motorola gate before every Motorola step and every lanternd restart; a fresh `journal pin`
right before every line that can start a Motorola session or stop lanternd; `attached
<serial>` first; the operator does every click; raw `adb` only through `run --` and only as
written). Every line is `python3 tools/acc.py --dir ~/lantern-acceptance-fixes <subcommand>`.
Its steps:

| Step | Lines, in order | Pass | Sahaj | PIN |
|---|---|---|---|---|
| **D0** Tell him (one card before D1) | what runs and its cost: lanternd restarts about ten times (every Lantern window closes); the Motorola must be unlocked for D2 and D6; current scoped Q1/Q2 readiness/answers (historical answers are not authorization) | his answers recorded in the backup directory (`q1.txt`, `q2.txt`) | answers; unlocks the Motorola when asked | his own unlock only |
| **D1** Records (read only) | `record-pc`; `record PHONE_A`; `record PHONE_B`; `phone-lock <each> --record`; `adb-server`; `keyboard <each>`; `suite-state` | each prints its word; `adb-server` may read either way on the old build | none | none |
| **D1b** Only with Q1 = yes, before D1's `record PHONE_B` | `journal pin`; `disconnect PHONE_B`; `wait-released PHONE_B`; `keyboard PHONE_B --select-file his-keyboard.txt` (the operator writes the id into the file from the phone's enabled list; he names the keyboard on the card); after D1's record: `connect PHONE_B`; `settle PHONE_B ready` | `RELEASED`, `SELECTED`, `SETTLED` | names his keyboard | none |
| **D2** S12, if Task 4 has not run | `journal pin`; `disconnect PHONE_B`; `wait-released PHONE_B`; Task 4's Step 3 (each line through `run --log s12-….log --`); `connect PHONE_B`; `settle PHONE_B ready`; then Task 4's Step 4 and the reviewed `SETTLE_MS` candidate update if the row asks for one (commit only under separate approval) | `RELEASED`; `check` all `same`; `SETTLED`; a row ruled | unlocked phone | none typed by the tool |
| **D3** Install (**separate approved candidate only; otherwise DEFERRED**) | `journal pin`; `run --log install.log -- python3 tools/build.py install`; `settle <each> <state D1 found>` | `EXIT 0`, `SETTLED` | none | Lantern's saved-PIN attempt at a session start on a locked Motorola (as the Plan 8b sheet says) |
| **D4** The adb server outlives lanternd — **HELD until T6 pacing implementation, seven fake-clock regressions and independent reviews pass** | On later approved release of hold only: `adb-server --record`; two gated/pinned outer restarts minimum60s apart; `adb-server --compare`; `attached <each>`; gated/pinned `run --log items.log -- env LANTERN_SERIAL=PHONE_B python3 -u tools/device_test.py --only 1 7 35`; suite-wide LANTERND_PACER covers first transition quiet60s, preflight, item1 stop/start, item7 TERM/start, both item35 restarts plus enter-failure/exit and final cleanup; `settle …`; `adb-server --compare` | OUTSIDE at record; SAME twice; all three purposes actually executed and 3/3 PASS only after hold released; no outer-sleep substitute or skip | Motorola unlocked; fresh shared-phone gate | fresh PIN journal gates as D3 |
| **D5** lanternd's own start of the server. **Only with Q2 = yes** | `journal pin`; the tray's Quit; `wait-down <both>`; `run -- adb kill-server`; `adb-server` (`NO ADB SERVER`); `run -- systemctl --user start lanternd`; `settle …`; `adb-server`; `attached <each>` (60 s) | `OUTSIDE LANTERND'S UNIT (pid …, run-….scope)`; both attached | one replug if a phone is not back after 60 s (the one physical step) | as D3 |
| **D6** Quit gives the keyboard back (Motorola unlocked, connected, its keyboard row on) | start a logcat recorder for the Motorola into the backup directory; three times: `settle PHONE_B ready`, `journal pin`, the tray's Quit, `wait-down <both>`, `keyboard PHONE_B`, `keyboard PHONE_A`, `same3 PHONE_A`, `same3 PHONE_B`, `journal pin`, `run -- systemctl --user start lanternd`, `reconnect` | `KEYBOARD OK` every time on both; `same3 PHONE_A` `SAME`; `same3 PHONE_B` `SAME`, or `DIFFERENT` on `default_input_method` alone while `keyboard` says OK (a phone whose recorded default is a pseudo-keyboard may end on his real keyboard: record which, tell him) | unlocks the Motorola once | as D3 |
| **D7** Restore, phase A then recorded-state branch | A: final Quit, `wait-down <both>`; authorized `run -- python3 tools/device_test.py --restore-permissions`; `suite-state --end`; released `keyboard <each>`, `same3 <each>`, `phone-lock <each> --compare` plus authorized lock-as-found/readback. B if D1 unit.txt active: spacing + fresh shared-phone gate + `journal pin`, `run -- systemctl --user start lanternd`; `unit`; gated/pinned `reconnect`; gated/pinned running-only `restore-flags`; `choices`, `toml`, `unit`, `adb-server`. B if inactive: no start/reconnect/restore-flags; `flags` versus D1, `choices`, `toml`, `unit`, `adb-server` while staying down. Unknown/drift/failure means HELD, never fake success | A debt clean; KEYBOARD OK and released settings comparison as D6; B active service/session flags restored or inactive stays down with flags unchanged; unit enabled unchanged. Post-reconnect NOT COMPARED not acceptance | physical unlock only if scoped, no manual clicks | fresh shared-phone/PIN gate before each session-capable action |

"If you stop before the end": stop a running suite as the Plan 5 + 6 sheet says; `journal pin`
until no attempt is in flight; then D7. A `LANTERN KEYBOARD LEFT` at any point is the defect
this plan fixes: keep the logcat file, record the step, and put his keyboard back with
`keyboard <serial> --select-file` only with his word.

- [ ] **Step 4: Run sheet GREEN after the sheet exists**

Run `python3 -m unittest tools.test_acc -k FixesSheetTests` → exit0, **five named cases discovered/executed**, no UNKNOWN/NOT COMPARED promoted to acceptance, World/tripwire proofs below. Separately rerun the seven pacing tests: sheet parse/hold assertions are not a replacement for their fake-clock traces. Zero selected or a skipped required F1/F2 case fails the gate. Preserve per-case logs, no product/device execution.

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

After every task's targeted GREEN and independent reviews, use the explicit integrated host gate below (no nonexistent wrapper script):

1. Under the audited isolated toolchain/build environment: `python3 tools/build.py helper`, then `python3 tools/build.py companion` (embedded assets, JVM tests). Capture full stdout/stderr + exit status; every registered Java test must execute. No install, release build or testaudio/device run.
2. From `host/`, with an owned absolute `$CARGO` and unique `CARGO_TARGET_DIR`: `$CARGO test --workspace --offline --no-fail-fast`, `$CARGO clippy --workspace --offline --all-targets -- -D warnings`, `$CARGO fmt --check`. Observe each status independently, no pipeline masking. Run `golden_vectors`/`golden_files_decode` as part of full tests; existing bytes unchanged. No `LANTERN_WRITE_GOLDEN`.
3. From repo root, in the sealed harness: `python3 -m unittest tools.test_device_test`, `python3 -m unittest tools.test_acc`, `python3 -m unittest tools.test_kwin_script`, `python3 -m unittest tools.test_key_probe`, `python3 -m unittest tools.test_audio_leak`; and sealed `python3 spikes/s12_ime_restore.py selftest`. No product CLI/device entry points. Pin discovered Node with `LANTERN_NODE`/`LANTERN_REQUIRE_NODE=1` for KWin JS tests; absent Node blocks that subgate, not a skip disguised as success.
4. Run touched Python suites under the three leak-guard modes supplied in implementer-common; expected zero unexpected tripwire hits, `INJECTED` 0, no lanternd SIGTERM. Normal/pinned/env-i suite enumerations must agree except explicit documented test skips; the plain `env -i` case may leave `sys.executable` empty and must still use absolute fake interpreters.
5. Pre/post **real-environment** fingerprint unchanged; no orphan task-owned daemon and no inherited device/systemd pins. Drift or any leak stops the gate for attribution; no live-file cleanup/restoration without scoped authority.
6. Record actual passed/failed/ignored/skipped/discovered counts and exit statuses per binary/module; reject an empty filter/mid-file unittest omission. Historic totals are comparison leads only. Freeze integrated reviewed diff/evidence. All desk actions, S12 measurement, install, merge and release remain separate held stages.

- [ ] **Step 7: Freeze task evidence and request independent reviews**

Deliver the pinned base + frozen task diff, retained/gap verdict, exact RED/GREEN logs and invariant-mutation table to independent SPEC-COMPLIANCE and CODE-QUALITY reviewers. Fix findings in the owned lane. Stage/commit/merge/install are N/A unless separately scoped Needs-you approval is recorded.

---

## Unverified facts and fail-safe paths

- Actual fresh test counts/results, build versions/offline resolution/signing continuity, Node and remaining toolchain availability: enumerate/discover in later isolated preflight; hold affected gate rather than install/download/skip.
- Scoped server persistence at boot and missing/slow systemd behavior on this host: fake regressions cover bounds/fallback; D4/D5 establish real cgroup lifetime only after authorization, D5 skip explicitly means not exercised.
- Selected keyboard hand-back timing/cause, last-resort Android behavior and pseudo-keyboard classification: no new measured claim; bounded provisional host code plus S12 A–D gate, no merge before result. Classification remains a later feature.
- S12 signal/exception safety and watchdog confound: incomplete review and sealed failure-path checks keep device phases blocked. A selftest PASS is not a measured row.
- Installed display-wake equivalence and close-release/multi-window behavior: integrate/review before candidate install; explicitly pending acceptance, shared lifetime/pause regression risk retained.
- Historical independent review approvals/owner-session provenance: missing ledgers/access not reconstructed; fresh review required, no revived release permission. Current desk availability/shared resources/headroom are not measured here; later scope check, no automatic restart.

## Recovery self-review and acceptance standing

Coverage: four defects still map to T1/T2/T3/T5 and T4/T6 evidence, without scope cuts. Five Review Focus risks have named owning assertions. Current API/fake names and six task boundaries were source-checked; existing versus proposed interfaces are distinguished above. Exact recovered neutral Java vectors and Python owed-line assertions remain. No host result, original RED, phone timing or installed-candidate equivalence is claimed. All checkboxes are future work.

The author performed writing-plans coverage, step, type, Review Focus and proportion review; details, corrections and unverified facts are in the supplied private report. A DIFFERENT fresh verifier must still run checks A–G (source names; producer/consumer/task-pairs; recorded device states; literals/fixtures; rules; goal/non-goal/anti-goal coverage; safe handling of unknowns). This self-review is not approval or a substitute for that verifier.
