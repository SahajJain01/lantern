# Lantern Saved Phone PIN (Plan 7) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Standing instruction for execution:** device steps are DEFERRED to one acceptance run with
> Sahaj at the end (Task 4). Implementers write and run every host test, the helper and companion
> builds (needed before `cargo test` in a fresh worktree) and the suite's self-tests. They also
> write each task's `device_test.py` items. They run no `build.py install`, no `device_test.py`,
> no `adb` (the one exception is the fingerprint check's read-only `adb devices`) and nothing
> against a phone, the real lanternd, the real session bus or `org.freedesktop.secrets` (KDE
> Wallet). They report each device step as DEFERRED, never as done.

**Goal:** Sahaj can tick "Remember <phone>'s PIN" in a phone's tray slot. The next PIN he types
that the phone accepts is stored in KDE Wallet (Secret Service). From then on, whenever that
phone's lock gets in the way (`locked{session|clipboard|open}`), lanternd sends the saved PIN
itself, once per locked stretch, and shows nothing when it works. A PIN the phone rejects, or
whose result is not confirmed, is forgotten at once and never sent again.

**Architecture:**
- **`secrets.rs` (new):** a small Secret Service client over zbus (`plain` session, one
  connection per operation, every call bounded at 5 s, every operation at 10 s, never a
  `Prompt`, never `Unlock`). It finds, saves and forgets one item per phone, keyed by
  `application = "lantern"`, `serial = <serial>`. It also holds `pin_allowed(serial)`.
- **Record and tray:** the device record gains `remember_pin` and `pin_rejected` (both omitted
  when false). Row `100n+3` in each phone's slot is the checkbox; it reaches the run loop as
  `Command::RememberPin`, which writes the record (off also writes `pin_rejected` first) and
  asks the prompt to forget the item. Remove/undo-setup forgets it too.
- **Unlock prompt:** on a stretch's first `Locked` for a phone whose option is on, it looks the
  item up off its loop. Found: it hands the PIN on (tagged `saved`) without a notice; otherwise
  today's notice. Results are attributed to the one attempt in flight per phone. A typed PIN's
  copy is kept until its result and saved after a clean `ok`. The hub reports `NotSent` and
  `Connected` so the prompt never waits forever and can retry an owed delete. `pin_rejected` is
  written before a saved PIN is handed on and cleared again only by an unlock or an untyped
  end, so a crash mid-attempt forgets the PIN (A12); a result arriving after an attempt's 60 s
  limit belongs to no attempt (A11); and after an undo the run loop also asks the prompt to
  forget the item through its per-phone queue (A10).

**Tech Stack:** Rust (tokio, zbus 5 `default-features=false, features=["tokio"]`, existing crates
only, no new dependency), Python 3 (`tools/device_test.py`, `tools/acc.py`, `unittest`
self-tests). No Java change. No protocol wire change.

**Spec:** `docs/superpowers/specs/2026-11-22-lantern-saved-pin-design.md` (Intent, Goals,
Non-goals, Anti-goals and "How (decided)" are binding). It amends
`docs/superpowers/specs/2026-11-13-lantern-unlock-prompt-design.md` (its anti-goal "the PIN is
stored anywhere" and "never more than one attempt per dialog submit") and
`docs/superpowers/specs/2026-11-14-lantern-multi-phone-design.md` G8/G9 (per-phone stretches,
the prompt at connect). Also read `docs/protocol.md` "Lock rules".

**Out of scope:** patterns and letter passwords, biometrics, keeping the phone unlocked when
nothing needs it, the MCP server, a PIN tied to a phone-side identity (wireless transport plan),
the encrypted Secret Service transfer mode, any helper or companion change, any CLI or IPC
command.

**Known minor issues folded in** (HANDOFF "Known minor issues", unlock items in code this plan
rewrites):
- Plan 4c: "The PIN dialog's stdout buffer reallocates past 64 bytes (a pasted long password),
  leaving an unwiped copy" (Task 3, `unlock.rs` `ask`: read in chunks into a fixed 64-byte
  buffer).

Not folded (not in `unlock.rs`): Plan 4a "Unwiped PIN copies (`SecretPin` String, the encoded
frame `Vec`)" (`host/proto`, `ipc.rs`; the saved-PIN path uses the same `send_unlock`, so the
exposure per attempt is unchanged), "Any open error while locked is rewritten" (`ipc.rs`), and
every helper-side unlock minor (no Java change). A stale `locked{session}` right after an unlock
(Plan 4c helper minor) now starts an automatic attempt; the helper answers `"already unlocked"`
before typing anything, so it costs nothing.

## Decisions made in this plan (Sahaj may override)

1. **`"unlock failed"` and any unknown reason count as "maybe typed".** The design lists
   `"unlock failed"` with the reasons where nothing was typed, but the helper returns it for any
   throw inside the attempt (`Main.java` catches `Throwable` around `Unlocker.unlock`), which can
   happen after some digits or after ENTER. So for a saved-PIN attempt it is handled like
   `"unlock not confirmed"` (forget the PIN). Only `"lock screen not reached"`, `"lock state
   unknown"` and `"busy"` keep the item.
2. **An automatic attempt with no result** is decided two ways. lanternd not sending it at all
   (stretch over, phone not live, helper wedged, `pins` full) is reported back as `NotSent` and
   keeps the item. A sent attempt with no `unlock_result` within 60 s (the session died
   mid-attempt) counts as "maybe typed" and forgets the PIN.
3. **`pin_rejected` also means "forgotten on request".** Unticking the row and Remove both write
   `pin_rejected: true` (and drop `remember_pin`) *before* the delete, so an owed delete survives
   a failed wallet call and a lanternd restart. It is cleared by a typed PIN that is saved (as
   the design says), and also once a delete is confirmed while the option is off (nothing can be
   saved while it is off, so nothing is left to guard). The record still never says whether an
   item exists.
4. **Where the owed delete is retried:** at every session start of that phone (the hub's new
   `Connected` event), and at the start of every stretch, only while `pin_rejected` is set. A
   phone that never used the option never touches the wallet. Never while that phone has an
   automatic attempt in flight in this process (its own pre-written flag, Decision 16).
5. **The dialog says "Lantern will remember it." whenever the option is on**, not only while
   nothing is saved: every typed PIN that cleanly unlocks the phone with the option on is saved,
   replacing the old item (this also covers a PIN he changed on the phone).
6. **A save deletes every existing match first, then `CreateItem(replace = true)`,** so a
   duplicate left by another tool can't keep a phone "ambiguous" forever.
7. **Untyped failures of a saved-PIN attempt show today's locked notice** ("Unlock your <phone>"
   with **Enter PIN…**); the reason goes to the journal only.
8. **One attempt in flight per phone.** A dialog click (notice or tray) during a saved-PIN lookup
   or attempt waits; its dialog opens when that attempt ends, if the stretch is still open. A new
   stretch that starts while an earlier attempt still awaits its result gets no automatic
   attempt (notice instead).
9. **Use needs both sides:** a saved PIN is used only while the run loop's view says the option
   is on *and* the record says `remember_pin` and not `pin_rejected` *and* the prompt's in-memory
   reject set doesn't hold the serial. The view is checked again right before the hand-off. A
   typed PIN is saved while the view says the option is on and the record says `remember_pin`;
   `pin_rejected` and the reject set don't block a save, because that save is what clears them
   (design: "cleared only when a typed PIN unlocks the phone and is saved"). The record's
   `pin_rejected` is read for "use" only by the lookup, before Decision 16's pre-write; the
   pre-write never adds the serial to the reject set, and nothing in the in-flight attempt's
   own result handling reads the flag, so a phone's own pre-written flag never blocks its own
   attempt's bookkeeping.
10. **Wireless and generic serials** can't enable it: a serial containing `:` or `._adb-tls-`
    (mDNS wireless adb), a serial starting `emulator-`, and (case-insensitive)
    `0123456789ABCDEF`, `0123456789`, `0000000000000000`, `1234567890ABCDEF`, `unknown`, or
    empty. The row is then a disabled label naming why.
11. **Remove and `lantern undo-setup` also turn the option off** (the phone is no longer set up).
12. **Wallet operations for one phone run one at a time, in start order** (a per-serial
    `tokio::sync::Mutex`, which is fair), so a rejection's delete can't remove a PIN saved right
    after it, and a late `pin_rejected` write can't land after a save's clear.
13. **The wallet client opens its own connection per operation** (never the prompt's
    notification connection, whose `MessageStream` would buffer every reply, PIN included). The
    `plain` session is opened on that connection and closed with it.
14. **Remove vs a save in flight (design A10).** The undo step's own delete doesn't take the
    prompt's per-serial wallet mutex, so a typed PIN's save that already read `remember_pin`
    could land after it. After every undo (tray Remove or `lantern undo-setup` run by lanternd)
    the run loop therefore also calls `hub.forget_pin(serial)`, whose `Forget` chore queues
    behind that save on the serial's mutex, unless the undo's output has the line `saved PIN:
    none` (`daemon::forget_after_undo`).
15. **A result after the 60 s limit belongs to no attempt (design A11).** When an attempt's
    (saved or typed) limit expires, that phone is marked `orphan`: its next `Result` is logged
    with its reason only, saves nothing, forgets nothing, shows no notice (an `ok: true` still
    ends the stretch as today's ok path does, the phone being unlocked) and clears the marker.
    Exception: a `"busy"` result doesn't consume the marker. The helper sends `"busy"` at once,
    on its control thread, for an `unlock` that arrives while an attempt still runs
    (`Main.java` `unlock`), so it always answers the newest PIN, never the late attempt; it is
    attributed as usual and the marker waits for the late result. The marker is dropped at that
    phone's next `Connected` (a new session; no result crosses sessions). Not on `Unlocked`:
    the helper can send `unlocked` before the late `unlock_result`.
16. **`pin_rejected` is written before a saved PIN is handed on (design A12).** The prompt
    writes it in its own loop (`spawn_blocking(set_pin_rejected).await`) right before
    `pins.try_send(PinFor { saved: true })`; if that write fails the PIN is wiped and not sent
    (locked notice). It is cleared again (`clear_pin_rejected_if_on`, inline in the loop, only
    while the record still has `remember_pin`) when the attempt ends in an unlock (`ok`, any
    reason), in an untyped result (`"lock screen not reached"`, `"lock state unknown"`,
    `"busy"`), as `NotSent`, or when the hand-off itself fails (full channel). Wrong, maybe
    typed, expiry and a lanternd stop leave it set. So a lanternd that crashes or is killed
    mid-attempt never sends that PIN again: the next lookup or `Connected` finds the flag and
    deletes the item (cost: a correct PIN is forgotten and typed once more). The owed-delete
    retry must not see this phone's own pre-written flag while the attempt is in flight: the
    lookup's guard on the serial's wallet mutex is kept in `Auto::Sent` until the attempt ends
    (after the inline clear), so every `Connected`/`Forget`/delete chore for that serial waits
    until then.

## Global Constraints

- Phones: Xiaomi 11T Pro `20e9318` (swipe, Android 17), Motorola edge 50 pro `ZD222LMDFV` (PIN,
  Android 16). No root. The Motorola is the only phone item 43 runs on.
- **Protocol stays v1, unchanged on the wire.** No new message, no new field; `git status
  --porcelain host/proto/golden` empty. Only `docs/protocol.md` text changes (Task 4).
- **No helper or companion change.** `git diff <base> -- android/` empty.
- **The PIN never leaves memory except to the helper and the Secret Service.** Never in any
  Lantern file (settings, device records, journal, state), log line, error string, `Debug`
  output, panic or assert message, process argument, notification, `lantern status`, IPC reply,
  or the suite's logs. The wallet path moves the value from the reply straight into a `Pin`
  (wiped on drop); every buffer Lantern owns is wiped. zbus's own message buffers can't be wiped
  (accepted, Review Focus 5). `WalletError` holds only a D-Bus error *name*, never an error
  message (a service may quote arguments).
- **No caller can read the PIN back.** No command, IPC message or tray action returns it;
  callers can only cause an attempt.
- **One automatic attempt per stretch; `pin_rejected` before the delete.** `"wrong PIN"`,
  `"unlock not confirmed"`, `"unlock failed"`, any unknown reason, and a sent attempt with no
  result within 60 s all write `pin_rejected` to the record, add the serial to the prompt's
  in-memory reject set, and only then delete the item. The prompt writes that record itself
  (`spawn_blocking(set_pin_rejected).await` in its loop, a local flock'd write, not behind the
  serial's wallet mutex) before it spawns the delete, so a lanternd stop that aborts the chores
  can't lose it. **`pin_rejected` before the hand-off (Decision 16, design A12):** the prompt
  writes it in its loop before `pins.try_send(PinFor { saved: true })`, and sends nothing when
  that write fails; a lanternd stop or crash while an attempt awaits its result leaves it set
  (the result can no longer arrive within 60 s, design A2). It is cleared, only while the
  record still has `remember_pin`, when the attempt ends in an unlock (`ok`, any reason), in
  `"lock screen not reached"`, `"lock state unknown"` or `"busy"`, or as `NotSent` (these keep
  the item). No owed-delete retry runs for a phone whose automatic attempt is in flight in this
  process (the attempt holds the serial's wallet mutex until it ends). A result after the 60 s
  limit saves and forgets nothing (Decision 15).
- **Serial pinning.** An item is used only for the serial in its attributes: the search names
  the serial, and the item's `Attributes` property must read back `application = lantern` and
  exactly that serial. More than one match → none used. The `PinFor` carries the serial; the
  hub sends only to that phone's link while its stretch is open.
- **No Secret Service prompt is ever run, `Unlock` is never called.** A locked collection or
  item, a `CreateItem`/`Delete` that returns a prompt path other than `/`, no service, a bus
  error or a timeout all mean "unavailable this time": logged, nothing saved, today's notice.
  Every operation (`find`, `save`, `forget`) reads the default collection's `Locked` property
  first and stops with `Err(Locked)` before any `SearchItems`/`GetSecret` when it is true, so a
  closed wallet is never searched (whether ksecretd shows anything for a search of a closed
  wallet is unverified, Task 4 Step 4).
- **Never stall:** every Secret Service call ≤ `CALL_LIMIT = 5 s`, every wallet operation ≤
  `OP_LIMIT = 10 s`; wallet work runs in spawned tasks, never on the prompt's or the run loop's
  path; lanternd shutdown aborts them.
- **Record keys:** `remember_pin: true` and `pin_rejected: true`, each removed (not written
  `false`) when false, through `companion::update_record` (flock on `devices/.lock`, unknown
  keys kept). Writers: the run loop (`remember_pin`, and `pin_rejected` on the off switch), the
  undo step, the prompt's loop (`pin_rejected` before a hand-off and after a rejection, its
  clear after an unlock or an untyped end) and its wallet tasks (`pin_rejected` cleared after a
  save or a delete).
- **Convergence, and why `pin_rejected` may block a phone-side step.** The skill rule "a PC-side
  record must never decide whether a phone-side step is tried" exists because a stuck record
  left a wanted feature off. Here the phone-side step is typing a secret into the keyguard, which
  can't be undone and counts toward the phone's lockout. A wrongly stuck `pin_rejected` costs one
  dialog (the pre-Plan-7 behaviour) and heals the next time he types the PIN; a wrongly missing
  one could cost attempts toward a lockout. So the record may only ever *block* an attempt, never
  cause one, and every uncertain outcome sets it.
- **Values (exact):**
  - Attributes `application = "lantern"`, `serial = <serial>`; label `Lantern PIN for <phone
    name>`; content type `text/plain`; collection alias `default`; session algorithm `plain`
    with input `""` (a string variant).
  - Limits: `CALL_LIMIT = 5 s`, `OP_LIMIT = 10 s`, `ATTEMPT_LIMIT = 60 s`.
  - Tray row id `100n+3`: `Remember {name}'s PIN` (checkbox), or the label `Remember {name}'s
    PIN: not for a wireless connection` / `… not for a generic serial`.
  - Dialog text: `<qt>Enter the PIN for {name}{remember}</qt>`, `{remember}` = `. Lantern will
    remember it.` or empty.
  - Notices: wrong saved PIN = (`The saved PIN didn't unlock {name}`, `Lantern forgot it.`);
    maybe-typed = today's `failed_notice(name, Some("unlock not confirmed"))`; untyped and
    unavailable = today's `locked_notice(name)`. All with the action label `Enter PIN…`.
  - Journal lines (message text exact, `serial` as a field, never a value of the PIN):
    `saved PIN: handed to the session`, `saved PIN: unlocked the phone`, `saved PIN: rejected by
    the phone; forgetting it`, `saved PIN: unlock not confirmed; forgetting it`, `saved PIN: not
    typed, kept` (field `reason`), `saved PIN: not used` (field `why`), `saved PIN: stored`,
    `saved PIN: not stored` (field `why`), `saved PIN: forgotten` (field `count`), `saved PIN:
    forget failed` (field `why`).
  - undo-setup line: `saved PIN: none` | `saved PIN: forgotten` | `saved PIN: FAILED: <why>`.
- **Host test isolation (binding, every task).** Paste
  `~/.hermes/skills/software-development/lantern-development/references/host-test-isolation.md`
  into `implementer-common.md`. In short: every `lantern` process a test spawns past argument
  parsing gets scratch `XDG_DATA_HOME`/`XDG_CONFIG_HOME`/`XDG_STATE_HOME`/`XDG_CACHE_HOME`,
  `DBUS_SESSION_BUS_ADDRESS` = a dead socket, `LANTERN_ADB` = the stub or a missing scratch path,
  stubbed `kbuildsycoca6`/`notify-send`/`kdialog` first on PATH with asserted markers, and drop
  guards. Secret Service tests run only against the fake `org.freedesktop.secrets` on the private
  `tests/common::Bus` (no service dirs). **No test, fake or suite monitor ever watches
  `org.freedesktop.secrets`** (no `BecomeMonitor`, no eavesdrop match rule, no `busctl
  monitor`), on any bus. In-process tests never call `Dirs::from_env()`,
  `companion::state_dir()` or `Wallet::session()`. Keep `TMPDIR` short
  (`~/.hermes/cache/scratch/p7`). Python self-tests never call `adb`, `systemctl`, `busctl` or
  `journalctl`.
- **Log assertions** use `tests/common::capture` (integration) or `crate::test_log` (unit) on a
  `current_thread` runtime; log only from async code (a line logged inside `spawn_blocking` runs
  on another thread and escapes the capture). Prove any new capture test with 200 filtered runs.
- **Fingerprint check (every implementer, every fix round),** real environment (`unset
  XDG_DATA_HOME XDG_CONFIG_HOME XDG_CACHE_HOME XDG_STATE_HOME`), before and after a full `cargo
  test --workspace --offline`:
  ```sh
  find ~/.local/share/applications ~/.local/share/lantern ~/.local/share/desktop-directories \
       ~/.config/menus ~/.config/lantern ~/.local/state/lantern -printf '%p %T@ %s\n' 2>/dev/null | sort > fp
  ls ~/.cache | grep ksycoca6 >> fp
  ```
  The two files must be identical. These must all be empty: `ps -eo pid,args | grep
  target/debug/lantern`, `systemctl --user show-environment | grep LANTERN`, `ps -eo args | grep
  '[d]bus-daemon --nofork'`. `adb devices` must be identical before and after. Implementers never
  query the real Secret Service, not even read-only.

## Review Focus

1. **A slow, locked or absent wallet** (ksecretd still starting at login, the wallet closed after
   idle, KWallet disabled): the notice appears within `OP_LIMIT` plus a second, other phones'
   events are handled meanwhile, no prompt or dialog appears, and lanternd stops at once. Pinned
   by Task 1 `slow_service_times_out_within_the_limit`, `no_service_is_unavailable`, Task 3
   `wallet_unavailable_falls_back_and_runs_no_prompt` and
   `shutdown_with_a_hung_wallet_ends_promptly`.
2. **Two phones, a swap, or an unlock by hand during the lookup:** the PIN goes only to the
   serial it was saved for, and is wiped when the stretch ends or the option is switched off
   before the hand-off. Pinned by Task 3 `saved_pin_only_for_its_serial`,
   `stretch_ended_during_lookup_wipes_the_pin`, `off_during_lookup_sends_nothing`, Task 1
   `item_with_other_serial_attribute_is_not_used`.
3. **He changed the PIN on the phone** (or a cable yank mid-attempt): the old PIN costs at most
   one failed attempt, is forgotten before anything else, is never sent again (also after a
   lanternd restart with the delete failed, or a lanternd killed mid-attempt), and the next PIN
   he types is saved; a late result is never credited to a PIN typed after the limit. Pinned by
   Task 3 `wrong_saved_pin_is_forgotten_record_first`, `failed_delete_then_restart_sends_nothing`,
   `no_result_within_attempt_limit_counts_as_unconfirmed`,
   `rejection_is_recorded_before_shutdown`, `typed_pin_saved_only_after_clean_ok`,
   `rejected_is_written_before_the_hand_off`, `killed_mid_attempt_sends_nothing_and_forgets`,
   `late_result_is_not_credited_to_a_typed_pin`.
4. **A click while Lantern is unlocking by itself** (the tray's Unlock row is visible during the
   attempt): no second PIN reaches the helper concurrently, results are never misattributed,
   and his dialog opens once the attempt ends. Pinned by Task 3
   `click_during_automatic_attempt_waits`.
5. **Secret-adjacent text:** the PIN never appears in a log, `Debug`, error string, notification
   or status, including zbus errors and the fake's replies. zbus message buffers (the
   `GetSecret` reply, the `CreateItem` call) hold unwiped copies until freed: accepted, and the
   reviewer checks Lantern keeps no other copy (no `String`, no `Vec` clone, no `format!`).
   Pinned by Task 1 `errors_and_logs_carry_no_pin`, Task 3 `pin_never_logged_on_wallet_paths`
   and Task 2 `status_reveals_no_pin_state`.
6. **The record during an attempt** (Decision 16): `pin_rejected` is set while a saved PIN is
   with the session and cleared by an unlock or an untyped end, never deleting a good item
   mid-attempt (a `Connected` then waits), and a failed record write sends nothing. Pinned by
   Task 3 `rejected_is_written_before_the_hand_off`, `ok_clears_rejected_and_keeps_the_item`,
   `untyped_clears_rejected_and_keeps_the_item`, `connected_during_an_attempt_deletes_nothing`,
   `record_write_failure_sends_no_pin`, and the late-result marker by
   `late_result_is_not_credited_to_a_typed_pin`, `orphan_marker_ends_with_the_session`.
7. **Remove racing a typed PIN's save** (Decision 14): no item is left. Pinned by Task 2
   `undo_asks_the_prompt_to_forget_unless_none` and Task 3
   `remove_after_a_queued_save_leaves_no_item`.

---

## File Structure

```
host/lantern/src/secrets.rs (NEW), host/lantern/src/lib.rs, host/lantern/src/unlock.rs (Pin only)  T1
host/lantern/tests/common/mod.rs (fake Secret Service), host/lantern/tests/secrets.rs (NEW)        T1
host/lantern/src/daemon/{companion.rs,control.rs,mod.rs,ipc.rs}, host/lantern/src/undo.rs           T2
host/lantern/src/tray/{menu.rs,mod.rs}, host/lantern/src/unlock.rs (Forget arm)                    T2
host/lantern/tests/{tray.rs,ipc.rs,fake_adb.rs,unlock.rs}, src/daemon/ipc_notif_tests.rs (`PhoneView {`) T2
tools/device_test.py (item 20), tools/test_device_test.py                                           T2
host/lantern/src/unlock.rs, host/lantern/src/daemon/{ipc.rs,mod.rs}                                 T3
host/lantern/tests/{unlock.rs,tray.rs,ipc.rs}, src/daemon/{ipc_phones_tests.rs,ipc.rs tests}         T3
tools/device_test.py (item 43), tools/test_device_test.py                                           T3
docs/protocol.md, README.md, docs/HANDOFF.md, tools/acc.py, tools/test_acc.py, device_test docstring T4
```

`PhoneView {` struct literals (Task 2 adds a field; one each): `daemon/control.rs:138`,
`daemon/mod.rs:785`, `daemon/ipc_notif_tests.rs:29`, `tray/menu.rs:395`, `tray/mod.rs:551`,
`tests/ipc.rs:2151`, `tests/tray.rs:112`, `tests/unlock.rs:22`. (`tray/menu.rs:136` is a
pattern with `..` and needs no change; the other `PhoneView {` grep hits are the struct, its
`impl` and `-> PhoneView {` signatures.)

Test commands:
- Host: `cd host && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --workspace --offline`
- Lint: `cargo clippy --workspace --offline --all-targets -- -D warnings` and `cargo fmt --check`
- Helper and companion (a fresh worktree needs both builds before `cargo test`; no Java changes):
  `source ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py all`
- Goldens unchanged: `git status --porcelain host/proto/golden` empty
- Suite self-tests: `TMPDIR=$(mktemp -d) python3 -m unittest tools/test_device_test.py -v`
  (compare `Ran N` with the count in the task), and `python3 -m unittest tools/test_acc.py -v`
- Suite syntax: `python3 -m py_compile tools/device_test.py && python3 tools/device_test.py --help`
- Install and device run: Task 4's acceptance only.

Commits: one per task (fix rounds add their own), with the message given in the task. Use the
repo identity `git -c user.name='Sahaj Jain' -c user.email='jainsahaj@gmail.com' commit`. Stage
named paths only.

---

### Task 1: Secret Service client (`secrets.rs`) and the fake service

**Files:**
- Create: `host/lantern/src/secrets.rs`; add `pub mod secrets;` to `host/lantern/src/lib.rs`
- Modify: `host/lantern/src/unlock.rs` (two `Pin` constructors only)
- Modify: `host/lantern/tests/common/mod.rs` (fake `org.freedesktop.secrets`)
- Create: `host/lantern/tests/secrets.rs`

**Interfaces:**
- Consumes: `unlock::Pin` (existing; `Drop` wipes, `Debug` redacts), `tests/common::Bus`.
- Produces:
  - `unlock::Pin`:
    - `pub(crate) fn from_secret(value: Vec<u8>) -> Result<Pin, &'static str>`: the value is
      wrapped first (every path wipes it); 4–16 ASCII digits exactly, no trimming, else
      `Err(PIN_FORMAT)`.
    - `pub(crate) fn duplicate(&self) -> Pin`: a separate buffer with the same digits, wiped on
      its own drop.
  - `secrets` (all `pub`):
    - `const APPLICATION: &str = "lantern"`, `CALL_LIMIT: Duration = 5 s`, `OP_LIMIT: Duration =
      10 s`.
    - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] enum NotAllowed { Wireless, Generic }`
      with `fn reason(self) -> &'static str`
      (`"wireless connection"`, `"generic serial"`); `fn pin_allowed(serial: &str) ->
      Result<(), NotAllowed>` per Decision 10.
    - `#[derive(Clone, Debug)] struct Wallet`; `Wallet::session() -> Wallet` (each operation
      connects with `zbus::Connection::session()`), `Wallet::at(address: &str) -> Wallet` (each
      operation connects to that address), `fn with_limits(self, call: Duration, op: Duration)
      -> Wallet`.
    - `enum Found { Pin(Pin), Absent, Ambiguous(usize) }` (`Debug` derives: `Pin` redacts).
    - `#[derive(Debug, Clone, PartialEq, Eq)] enum WalletError { NoService, Locked,
      PromptNeeded, Timeout, Bus(String) }`; `Display`: `no secret service`, `wallet locked`,
      `a wallet prompt is needed`, `timed out`, `bus error <name>`. `Bus` holds only the D-Bus
      error name (`zbus::Error::MethodError(name, ..)` → `name`; any other zbus error →
      `Bus("io")`).
    - `async fn find(&self, serial: &str) -> Result<Found, WalletError>`
    - `async fn save(&self, serial: &str, label: &str, pin: &Pin) -> Result<(), WalletError>`
    - `async fn forget(&self, serial: &str) -> Result<usize, WalletError>` (items deleted)
    - `async fn forget_saved(serial: String) -> Result<usize, String>`: `Wallet::session()
      .forget(&serial)` with the error as its `Display` text (the undo step's production hook).
  - Fake (in `tests/common/mod.rs`): `pub struct FakeSecrets { pub items: Vec<FakeItem>, pub
    collection_locked: bool, pub prompt_on_create: bool, pub prompt_on_delete: bool, pub delay:
    Option<Duration>, pub calls: Vec<SecretCall>, pub on_delete: Option<Box<dyn Fn() + Send>>
    }`, `pub struct FakeItem { pub label: String, pub attrs: BTreeMap<String, String>, pub value:
    Vec<u8>, pub locked: bool }`, `pub enum SecretCall { OpenSession(String), ReadAlias(String),
    Search(BTreeMap<String, String>), GetSecret(usize), Create { label: String, attrs:
    BTreeMap<String, String>, replace: bool, content_type: String }, Delete(usize), Unlock,
    Prompt, CloseSession }` (indices into `items`; the value is never in a `SecretCall`), and
    `Bus::serve_secrets(&self, state: Arc<Mutex<FakeSecrets>>) -> Connection` serving
    `org.freedesktop.secrets` at `/org/freedesktop/secrets` with `Service`
    (`OpenSession`, `SearchItems`, `ReadAlias`, `Unlock`), the collection
    `/org/freedesktop/secrets/collection/kdewallet` (`CreateItem`, property `Locked`), items
    `…/kdewallet/<n>` (`GetSecret`, `Delete`, properties `Attributes`, `Locked`), sessions, and
    prompt objects `…/prompt/<n>` whose `Prompt`/`Dismiss` only record `SecretCall::Prompt`.
    `delay` sleeps before every method reply. `on_delete` runs inside `Delete` before it
    answers (Task 3 uses it to read the record at that moment).

Wire shapes (Secret Service API 0.2): `OpenSession(s, v) → (v, o)`; `SearchItems(a{ss}) → (ao
unlocked, ao locked)`; `ReadAlias(s) → o` (`/` = none); `Item.GetSecret(o) → (oayays)`;
`Collection.CreateItem(a{sv}, (oayays), b) → (o item, o prompt)` with properties
`org.freedesktop.Secret.Item.Label` (s) and `org.freedesktop.Secret.Item.Attributes` (a{ss});
`Item.Delete() → o prompt`; `Session.Close()`; properties through
`org.freedesktop.DBus.Properties.Get`.

Operation order (each operation one connection, `OP_LIMIT` around the whole, `CALL_LIMIT`
around each call, session closed best effort at the end):
- Every operation starts with `ReadAlias("default")` (`/` → `Err(Bus("no default
  collection"))`) and the collection's `Locked` property (true → `Err(Locked)`), before any
  session, search or secret call.
- `find`: `OpenSession("plain", "")` → `SearchItems({application, serial})`. Any locked path →
  `Err(Locked)`. 0 unlocked → `Absent`. >1 → `Ambiguous(n)` (no `GetSecret`). 1 → read its
  `Attributes`; anything but exactly `{application: lantern, serial: <serial>}` among its keys
  → `Absent` (logged `warn`, no value read). Then `GetSecret(session)` → `Pin::from_secret(value)`.
  An invalid value is deleted (best effort) and gives `Absent`.
- `save`: (`ReadAlias`, `Locked` as above) → `OpenSession` → `forget`'s deletes of every unlocked match
  (a locked match → `Err(Locked)`) → `CreateItem(props, (session, [], digits, "text/plain"),
  true)`; a prompt path other than `/` → `Err(PromptNeeded)`. The digits go into the call as a
  borrowed `&[u8]` from the `Pin` (no `Vec` copy).
- `forget`: (`ReadAlias`, `Locked` as above) → `SearchItems` → each unlocked match `Delete()` (prompt ≠ `/` → `Err(PromptNeeded)`);
  any locked match → `Err(Locked)` after deleting the unlocked ones. No match → `Ok(0)`.
- No service on the bus (`org.freedesktop.DBus.Error.ServiceUnknown` or `NameHasNoOwner`) →
  `NoService`. Never call `Unlock` or any `Prompt` method. Never log, `format!` or `Debug` a
  `zbus::Error` (a `MethodError` carries the service's description text and the reply); map
  it to `WalletError` first and log only that.

- [ ] **Step 1: Failing tests.**
  - `secrets.rs` unit tests:
    - `limits_are_5_and_10_seconds`: `CALL_LIMIT == Duration::from_secs(5)`, `OP_LIMIT ==
      Duration::from_secs(10)`.
    - `pin_allowed_refuses_wireless_and_generic`: `Ok` for `ZD222LMDFV`, `20e9318`; `Wireless`
      for `192.168.1.5:5555`, `[fe80::1]:5555`, `adb-ZD222LMDFV-x1._adb-tls-connect._tcp`;
      `Generic` for `0123456789ABCDEF`, `0123456789abcdef`, `0123456789`, `0000000000000000`,
      `1234567890ABCDEF`, `unknown`, `emulator-5554`, `""`.
    - `wallet_error_display_has_no_message`: `Bus("org.freedesktop.Secret.Error.IsLocked")`
      displays `bus error org.freedesktop.Secret.Error.IsLocked`.
  - `unlock.rs` unit tests: `pin_from_secret_takes_exact_digits` (`b"2468"` ok; `b"2468\n"`,
    `b"12a4"`, `b"123"`, 17 digits refused); `pin_duplicate_is_a_separate_wiped_buffer` (equal
    digits, different buffer address; drop the original with `LEAK` and read it back zeroed while
    the duplicate still reads `2468`).
  - `tests/secrets.rs` (each on its own `Bus`, wallet limits 300 ms / 600 ms):
    - `found_returns_the_pin_through_a_plain_session`: one item `{application: lantern, serial:
      s1}` = `2468` → `Found::Pin` with digits `2468`; calls in order `ReadAlias("default")`,
      `OpenSession("plain")`, `Search({application: lantern, serial: s1})`, `GetSecret(0)`,
      `CloseSession`.
    - `locked_collection_is_never_searched`: `collection_locked` → `find`, `save` and `forget`
      each `Err(Locked)`; the calls are `ReadAlias("default")` only (no `OpenSession`, no
      `Search`, no `GetSecret`, no `Unlock`, no `Prompt`).
    - `absent_when_no_item`; `two_items_are_ambiguous_and_none_is_read` (`Ambiguous(2)`, no
      `GetSecret`); `item_with_other_serial_attribute_is_not_used` (the fake's search returns an
      item whose `Attributes` say `serial: s2` → `Absent`, no `GetSecret`).
    - `locked_item_is_unavailable_and_nothing_is_unlocked` (`Err(Locked)`; no `Unlock`, no
      `Prompt`).
    - `invalid_value_is_deleted_and_absent` (`12a4` → `Absent`, `Delete(0)` recorded).
    - `save_creates_one_item_with_label_attrs_and_replace`: `save("s1", "Lantern PIN for
      Test Phone", 1357)` → `ReadAlias("default")`, `Create { label: "Lantern PIN for Test
      Phone", attrs: {application: lantern, serial: s1}, replace: true, content_type:
      "text/plain" }`; the fake's stored value is `1357`; an existing match is deleted first.
    - `save_into_locked_collection_fails_and_runs_no_prompt` (`Err(Locked)`, no `Create`, no
      `Unlock`, no `Prompt`); `save_needing_a_prompt_fails_and_runs_no_prompt`
      (`prompt_on_create` → `Err(PromptNeeded)`, no `Prompt`).
    - `forget_deletes_every_match` (`Ok(2)`); `forget_needing_a_prompt_fails`
      (`prompt_on_delete` → `Err(PromptNeeded)`); `forget_with_nothing_saved_is_ok_0`.
    - `slow_service_times_out_within_the_limit`: `delay` 2 s → `find` returns `Err(Timeout)`
      in under 1 s.
    - `no_service_is_unavailable`: no fake served → `find`, `save`, `forget` each
      `Err(NoService)` within 1 s.
    - `errors_and_logs_carry_no_pin`: with `capture::start()`, run `find`, `save` and `forget`
      on PIN `86420975` (success and each failure mode above); the captured text and every
      error's `Debug`/`Display` contain neither `86420975` nor `8642`.
- [ ] **Step 2: Run them; they fail** (`secrets` and the fake don't exist).
  Run: `cargo test --offline -p lantern --test secrets` and `cargo test --offline -p lantern
  --lib secrets unlock::tests::pin_` . Expected: compile errors / FAIL.
- [ ] **Step 3: Implement** `secrets.rs`, the two `Pin` constructors and the fake, per the
  interfaces above. Use dynamic `zbus::Proxy` calls (no proxy macro needed); destination
  `org.freedesktop.secrets`. The fake must not print or `Debug`-format item values.
- [ ] **Step 4: Run them, the whole suite and the lints; all pass,** fingerprint clean.
- [ ] **Step 5: Commit** `feat(secrets): Secret Service client for a saved phone PIN (plain
  session, bounded calls, never a prompt) and a fake service for tests`.

---

### Task 2: Record keys, the tray row, the run-loop command and the undo step

**Files:**
- Modify: `host/lantern/src/daemon/companion.rs` (`Record`, key setters),
  `daemon/control.rs` (`Command::RememberPin`, `PhoneView.remember_pin`), `daemon/mod.rs`
  (`Flags`, command handling, view, undo runner, `undo_done` re-read), `daemon/ipc.rs`
  (`Hub::forget_pin`), `host/lantern/src/undo.rs` (`undo::run`'s signature is unchanged, so
  `main.rs:117` needs no change), `host/lantern/src/tray/menu.rs`, `tray/mod.rs`, `host/lantern/src/unlock.rs`
  (`LockEvent::Forget` and a no-op arm)
- Test: unit tests in `companion.rs`, `menu.rs`; `tests/tray.rs`, `tests/ipc.rs`,
  `tests/fake_adb.rs`; every `PhoneView {` literal (list in File Structure)
- Modify: `tools/device_test.py` (item 20), `tools/test_device_test.py`

**Interfaces:**
- Consumes: `secrets::pin_allowed`, `secrets::NotAllowed::reason`, `secrets::forget_saved`
  (Task 1).
- Produces:
  - `companion::Record.remember_pin: bool`, `Record.pin_rejected: bool` (read like the other
    flags: `true` only for a JSON `true`).
  - `companion::set_remember_pin(state_dir: &Path, serial: &str) -> Result<bool>`: inserts
    `remember_pin: true`.
  - `companion::forget_pin_record(state_dir: &Path, serial: &str) -> Result<bool>`: one
    `update_record` that removes `remember_pin` and inserts `pin_rejected: true`.
  - `companion::set_pin_rejected(state_dir: &Path, serial: &str) -> Result<bool>`.
  - `companion::clear_pin_rejected(state_dir: &Path, serial: &str, only_if_off: bool) ->
    Result<bool>`: removes `pin_rejected`; with `only_if_off`, only when the same locked
    read-modify-write finds no `remember_pin: true`.
  - `companion::clear_pin_rejected_if_on(state_dir: &Path, serial: &str) -> Result<bool>`:
    removes `pin_rejected` only when the same locked read-modify-write finds `remember_pin:
    true` (Decision 16's clear after an attempt; Task 3 is its only caller).
  - `daemon::forget_after_undo(output: &str) -> bool`: false only when a line of the undo's
    output is exactly `saved PIN: none` (Decision 14).
  - `control::Command::RememberPin { serial: String, on: bool }`; `PhoneView.remember_pin:
    bool` (from the run loop's flags; `PhoneView::report` unchanged, so `lantern status` never
    shows it).
  - `tray::menu::Action::RememberPin { serial: String, on: bool }` (`on` = the value the click
    asks for, i.e. the opposite of the row's state when it was built).
  - `unlock::LockEvent::Forget { serial: String }` (the prompt ignores it until Task 3) and
    `ipc::Hub::forget_pin(&self, serial: &str)`, which hands it over with the existing
    `lock_event` (`try_send`; a dropped one is retried at the next connection, Task 3).
  - `undo::run_steps(adb, state_dir, remove_entries, forget_pin, out)` with `forget_pin: &(dyn
    Fn(String) -> BoxFuture<'static, Result<usize, String>> + Sync)`; `undo::run` passes
    `&|s| Box::pin(secrets::forget_saved(s))`, as does lanternd's `undo_runner`.

Behaviour:
- **Tray row** (in `menu::items`, after the Unlock row, for every listed phone except
  `Undoing`): `pin_allowed(serial)` ok → `Item::Check { id: base + 3, text: "Remember {name}'s
  PIN", on: phone.remember_pin, action: Action::RememberPin { serial, on: !phone.remember_pin }
  }`; refused → `Item::Label { id: base + 3, text: "Remember {name}'s PIN: not for a
  {reason}" }`. `tray::perform` sends `Command::RememberPin { serial, on }`.
- **Run loop** (`Command::RememberPin`, in the `queued` loop beside Connect/Disconnect): the
  `LANTERN_SERIAL` filter as for the others; refuse (info log, nothing written) a serial that is
  neither plugged nor known, one being undone, and one `pin_allowed` refuses. On: `Flags.
  remember_pin = true` in memory, then `set_remember_pin`. Off: memory false first, then
  `forget_pin_record`, then `hub.forget_pin(&serial)`. A failed record write is logged as the
  other flags are (`written`), and the memory value still applies for this run. `Table::read`
  loads `remember_pin`; the view's `PhoneView.remember_pin` comes from it.
- **Undo step** (new step 5, between the catalogue and the device record; renumber the module
  doc): when the record has `remember_pin` or `pin_rejected`: `forget_pin_record` first (a
  failure → `saved PIN: FAILED: <first line>`, no wallet call), then `forget_pin(serial)`. `Ok(n)`
  → `clear_pin_rejected(.., only_if_off = true)` and `saved PIN: forgotten`; `Err(why)` →
  `saved PIN: FAILED: <why>` (the run's `ok` is false; `phone_ok` is unaffected; `pin_rejected`
  stays, so the item is never used and is deleted at that phone's next connection). Neither key
  → `saved PIN: none` and no wallet call. After an undo, the run loop re-reads that phone's
  flags (`table.read(&serial)` in the undo-done arm), so the row unticks.
- **Forget after the undo (Decision 14, design A10):** right after each `undo_done(..)` call
  (the undo-done arm and the two waits for a running undo at device-stream end and at
  shutdown), the run loop calls `hub.forget_pin(&serial)` when `forget_after_undo(&output)`.
  Whatever the undo's own line was (`forgotten` or `FAILED`), the prompt's `Forget` chore
  (Task 3) then deletes any item a save still queued on the serial's mutex stored after the
  undo's delete. At the two shutdown waits it is best effort (the prompt may already have
  stopped and aborts its chores; the record then still has whatever the undo left).

- [ ] **Step 1: Failing tests.**
  - `companion.rs` `pin_keys_roundtrip_and_are_omitted_when_false`: on a record with an unknown
    key: `set_remember_pin` → raw JSON has `"remember_pin": true`; `forget_pin_record` → no
    `remember_pin` key, `"pin_rejected": true`; `clear_pin_rejected(.., true)` after
    `set_remember_pin` changes nothing; after `forget_pin_record` it removes the key; the unknown
    key and `serial` stay; `read_record` reflects each step.
    `clear_pin_rejected_if_on_needs_remember_pin`: with `remember_pin` and `pin_rejected` →
    `Ok(true)` and the key is gone; with only `pin_rejected` (after `forget_pin_record`) →
    `Ok(false)` and the key stays.
  - `daemon/mod.rs` unit `forget_after_undo_unless_none`: `"companion: removed\nsaved PIN:
    none\n"` → false; `saved PIN: forgotten`, `saved PIN: FAILED: timed out`, and an output
    with no `saved PIN` line (an undo that stopped early) → true.
  - `menu.rs`: `remember_row_per_phone` (ready `s1` "Test Phone": row `103` `Check "Remember Test
    Phone's PIN"`, off, `action(&rows, 103) == Some(Action::RememberPin { serial: "s1", on: true
    })`; with `remember_pin: true` it is on and asks `on: false`);
    `remember_row_refused_for_wireless_and_generic` (`192.168.1.5:5555` → `Label` 103 `Remember
    192.168.1.5:5555's PIN: not for a wireless connection`, `action(.., 103) == None`;
    `0123456789ABCDEF` → `… not for a generic serial`); `no_remember_row_while_undoing`. Update
    every expected row list and id-order list (each listed phone gains `base+3`):
    `locked_rows_per_phone` takes 6 ids, `[100, 103, 200, 201, 202, 203]`;
    `ids_stay_with_their_phone`'s `take(4)` becomes `[300, 303, 200, 203]`;
    `settings_login_and_error_rows` becomes `[100, 101, 103, 12, 4, 5, 17, 6, 16, 14, 8, 9, 10,
    11]` and its index-based asserts (`got[2]`, `(4, 5), (5, 17), (6, 6)`, `got[7]`, `got[8]`)
    shift by one; the single-phone `want` lists of `waiting`, `switched_off`, `starting`,
    `ready`, `ready_with_companion_msg` (its `rows(&v)[1]` stays 101), `retrying`,
    `reconnecting`, `locked`, `two_phones_show_both_rows`, `remove_submenu_lists_known_phones`
    gain the row; `undoing` doesn't.
  - `tests/tray.rs` `remember_click_sends_the_command`: a click on 103 → `Command::RememberPin {
    serial: "s1", on: true }` on the command channel; the label list gains the row.
  - `tests/ipc.rs` (run loop through `serve_with`, scratch state dir):
    `remember_pin_on_writes_record_and_view` (record `remember_pin: true`; the published view's
    phone has `remember_pin: true`); `remember_pin_off_writes_rejected_then_forgets` (the lock
    events receiver gets `LockEvent::Forget { serial }`, and when it arrives the record already
    has `pin_rejected: true` and no `remember_pin`); `remember_pin_refused_for_unknown_or_
    wireless_serial` (no record file created, no event); `status_reveals_no_pin_state` (record
    with both keys; the raw `status_report` JSON contains neither `remember` nor `pin`).
    `undo_asks_the_prompt_to_forget_unless_none` (`start_ctl` with a fake `UndoRunner`
    returning `(true, "saved PIN: forgotten\n")` → after `undo_setup("dev")` the lock events
    receiver gets `LockEvent::Forget { serial: "dev" }`; a second rig whose runner returns
    `(true, "saved PIN: none\n")` → no `Forget` within 500 ms).
  - `tests/fake_adb.rs`: `undo_forgets_the_saved_pin_record_first` (record `remember_pin`; the
    fake `forget_pin` reads the record and asserts `pin_rejected` is already true, returns
    `Ok(1)`; output has `saved PIN: forgotten`; afterwards neither key is in the record);
    `undo_without_pin_keys_never_calls_the_wallet` (the closure panics; `saved PIN: none`);
    `undo_forget_failure_keeps_rejected_and_fails` (`Err("timed out")` → `saved PIN: FAILED:
    timed out`, run `ok == false`, `pin_rejected` still true, the phone lines as before). Update
    the existing `run_steps` calls with a closure that panics.
  - `tools/test_device_test.py`: `test_remember_row` for a new pure `remember_row(rows, row,
    device)` → `(id, toggle)` of row `row + 3` labelled `Remember <device>'s PIN` (mnemonic `_`
    doubled as `tray_phone_row` does), else None.
- [ ] **Step 2: Run them; they fail.**
- [ ] **Step 3: Implement** the interfaces and behaviour above. Item 20 (`tray_menu`): after
  the phone-row checks, `check(remember_row(menu, row, device) is not None, …)` and note its
  state; no click (the row's effect is item 43's). Update item 20's docstring.
- [ ] **Step 4: Run** the host tests, lints, suite self-tests (`Ran N` = previous + new) and
  syntax; all pass, fingerprint clean.
- [ ] **Step 5: Commit** `feat(tray): Remember <phone>'s PIN row, record keys remember_pin and
  pin_rejected, and Remove forgets the saved PIN`.

---

### Task 3: Unlock with the saved PIN, save a typed one, and item 43

**Files:**
- Modify: `host/lantern/src/unlock.rs` (most of it), `host/lantern/src/daemon/ipc.rs`
  (`send_unlock`, `session_up`), `host/lantern/src/daemon/mod.rs` (the `pins` channel type, the
  unlock arm, `spawn` call)
- Test: `tests/unlock.rs` (new rig option), `tests/tray.rs`, `tests/unlock.rs` and
  `tests/ipc.rs` (`PinFor` instead of `(String, Pin)`: `tests/ipc.rs:3457, 3864` and every
  `pins.send((…, Pin::parse(…)))` there), `src/daemon/ipc.rs` tests, `ipc_phones_tests.rs` and
  `tests/ipc.rs`'s `Locky::event` (they now also see `Connected`; skip it where a test expects a
  specific next event, e.g. `reopens_wait_for_their_own_phone`, `locked_sets_view_and_unlocked_clears`)
- Modify: `tools/device_test.py` (item 43), `tools/test_device_test.py`

**Interfaces:**
- Consumes: Task 1 (`Wallet`, `Found`, `WalletError`, `pin_allowed`, `Pin::from_secret`,
  `Pin::duplicate`); Task 2 (`Record.remember_pin`, `pin_rejected`, `set_pin_rejected`,
  `clear_pin_rejected`, `clear_pin_rejected_if_on`, `PhoneView.remember_pin`,
  `LockEvent::Forget`).
- Produces:
  - `unlock::PinFor { pub serial: String, pub pin: Pin, pub saved: bool }` (`Debug` derived;
    `Pin` redacts). The `pins` channel becomes `mpsc::Sender<PinFor>` / `Receiver<PinFor>`
    (capacity 1 as today) in `unlock::run`, `unlock::spawn`, `daemon::Parts.unlock` and the run
    loop.
  - `unlock::Saved { pub wallet: secrets::Wallet, pub state_dir: PathBuf, pub attempt_limit:
    Duration }`; `pub const ATTEMPT_LIMIT: Duration = 60 s`.
  - `unlock::run(conn, events, requests, view, pins, exe, prompt, saved: Option<Saved>)`;
    `spawn` passes `companion::state_dir().map(|state_dir| Saved { wallet: Wallet::session(),
    state_dir, attempt_limit: ATTEMPT_LIMIT })` (`None` without a state dir; the prompt itself
    still starts).
  - `LockEvent::NotSent { serial }` (the hub didn't send a PIN it was handed) and
    `LockEvent::Connected { serial }` (emitted by `Hub::session_up`).
  - `Hub::send_unlock(&mut self, serial, pin)`: unchanged signature; every path that does not
    send (`Ok(false)` and `Err(HelperWedged)`) also emits `LockEvent::NotSent { serial }`. A
    helper queue that is already closed (the session is ending; `to_helper` returns `Ok(())` for
    it without sending) counts as not sent: `Ok(false)` and `NotSent`, so a saved PIN that never
    left lanternd is kept (design A2) instead of expiring as "maybe typed".
  - Pure, in `unlock.rs`: `pub enum AutoOutcome { Unlocked, Wrong, MaybeTyped, Untyped }` and
    `pub fn auto_outcome(ok: bool, reason: Option<&str>) -> AutoOutcome`; `pub fn
    saved_failed_notice(name: &str) -> (String, String)`; `pub fn save_after(ok: bool, reason:
    Option<&str>) -> bool` (`ok && reason.is_none()`).
  - `Prompt::kdialog()` args end with `"<qt>Enter the PIN for {name}{remember}</qt>"`.

`auto_outcome` table (Decision 1):

| ok | reason | outcome |
|---|---|---|
| true | any | `Unlocked` |
| false | `"wrong PIN"` | `Wrong` |
| false | `"lock screen not reached"`, `"lock state unknown"`, `"busy"` | `Untyped` |
| false | `"unlock not confirmed"`, `"unlock failed"`, `None`, anything else | `MaybeTyped` |

Prompt state per phone (`PhoneLock` gains): `auto: Auto` with `enum Auto { Idle, Looking {
stretch: u64 }, Sent { since: Instant, held: OwnedMutexGuard<()> } }` (`held`: the serial's
wallet mutex, taken by the lookup and kept until the attempt ends, Decision 16); `auto_done:
bool` (this stretch had its automatic attempt, or none was possible); `typed: Option<Typed {
keep: Option<Pin>, since: Instant }>`; `dialog_waiting: bool`; `orphan: bool` (an attempt of
this phone expired; its next non-`"busy"` `Result` belongs to no attempt, Decision 15).
Prompt-wide: `rejected: HashSet<String>` (in-memory reject set); `lookups: JoinSet<(String,
u64, Lookup)>` and `chores: JoinSet<Option<String>>` (saves, forgets, record writes; a save
that stored the PIN returns its serial, every other chore `None`); a per-serial
`Arc<tokio::sync::Mutex<()>>` map that every wallet task locks first (Decision 12; `lock_owned`
for the lookup). `enum Lookup { NotWanted, Rejected, Found(Pin, OwnedMutexGuard<()>), Absent,
Ambiguous(usize), Unavailable(WalletError) }` (every other variant releases the mutex when the
lookup ends).

Flow:
- **`Locked` opening a stretch:** `stretch = true`, `auto_done = false`. If `saved` is `Some`,
  the view's phone has `remember_pin`, `pin_allowed` passes, `auto` is `Idle`, `typed` is
  `None` and the serial is not in `rejected`: `auto = Looking { stretch: ended }` and spawn the
  lookup: lock the serial's mutex, read the record (`spawn_blocking`): `pin_rejected` →
  `forget` (best effort, then `clear_pin_rejected(.., only_if_off = true)` on success) and
  `Rejected`; no `remember_pin` → `NotWanted`; else `wallet.find`. No notice yet. Otherwise:
  `auto_done = true` and today's notice.
- **A lookup returns:** `auto = Idle`, `auto_done = true`. Use the PIN only if the stretch is
  still open, `ended` equals the recorded stretch, the view still says `remember_pin`, and the
  serial is not in `rejected` (re-checked here, right before the hand-off). Then, still holding
  the lookup's guard: write `set_pin_rejected` in the loop (`spawn_blocking(..).await`,
  Decision 16); a failed write wipes the PIN, logs `saved PIN: not used` why `record not
  written`, releases the guard and shows the locked notice (nothing is sent). Written: `typed`
  stays `None`, `auto = Sent { since: now, held: guard }`, `pins.try_send(PinFor { serial,
  pin, saved: true })` (a full channel: drop it wiped, `clear_pin_rejected_if_on` inline, `auto
  = Idle`, log `saved PIN: not used` why `busy`, show the notice), log `saved PIN: handed to the
  session`. Every other result (or a failed re-check) wipes any PIN, logs `saved PIN: not used`
  with `why`, and shows the locked notice if the stretch is still open. Whenever no PIN was handed on (every branch but the successful
  `try_send`), a waiting dialog then opens: if `dialog_waiting` and the stretch is open,
  `want_dialog(..)` (Decision 8: the attempt has ended).
- **`Result` for a phone with `orphan` set** (checked first; Decision 15, design A11): unless
  the reason is `"busy"`, clear `orphan`, log `unlock result for no attempt` (field `reason`
  only), and nothing else: no save, no forget, no notice, `auto` and `typed` untouched; an `ok:
  true` still ends the stretch as today's ok path does. A `"busy"` result leaves `orphan` set
  and is handled by the rules below.
- **`Result` for a phone with `auto = Sent`:** take the `Sent` out of `auto` (its `held` guard
  lives until this arm ends; `auto` is `Idle` from here); by `auto_outcome`:
  - `Unlocked`: `clear_pin_rejected_if_on` inline (`spawn_blocking(..).await`; a failure is
    logged and leaves the flag, so the next stretch deletes the item); log `saved PIN: unlocked
    the phone`; the stretch ends as today (`ok` path).
  - `Wrong` / `MaybeTyped`: insert into `rejected`; log the matching `forgetting it` line; write
    `set_pin_rejected` in the loop itself (`spawn_blocking(..).await`, not behind the serial's
    mutex: a chore can wait up to two operations for that mutex and is aborted at shutdown; a
    failed write is logged and the delete still runs); then spawn a chore: lock, `forget`, then
    log `saved PIN: forgotten` / `forget failed`. (Decision 12 still holds: any save that
    could clear the flag held the mutex before this attempt's lookup did, so it finished first.) Show `saved_failed_notice` (Wrong) or `failed_notice(name, Some("unlock not
    confirmed"))` (MaybeTyped), action `Enter PIN…`, if the stretch is open. The guard is
    released before the delete chore is spawned (it locks the same mutex). The flag was
    already set by the pre-write; this second write changes nothing then, and is kept so the
    order "record, then delete" doesn't depend on the pre-write.
  - `Untyped`: `clear_pin_rejected_if_on` inline as for `Unlocked`; log `saved PIN: not typed,
    kept` (reason); locked notice if the stretch is open.
  - The guard is dropped at the end of the arm (`Wrong` / `MaybeTyped`: before the delete
    chore is spawned), after any inline clear, so a `Connected`,
    `Forget` or delete chore waiting on the serial's mutex reads the record only once the
    attempt's own bookkeeping is done (Decision 16).
  - Then, if `dialog_waiting` and the stretch is open, `want_dialog(..)` for it.
- **`Result` for a phone with `typed`:** take it. `save_after(ok, reason)`, a `keep` copy, the
  view's `remember_pin` and the serial `pin_allowed` → spawn a chore: lock the mutex, read the
  record (`remember_pin` must be true), `wallet.save(serial, "Lantern PIN for <name>", &keep)`;
  on success `clear_pin_rejected(.., only_if_off = false)`, log `saved PIN: stored` and return
  the serial, which the loop's `chores.join_next()` arm removes from `rejected` (no shared
  state); on failure log `saved PIN: not stored` with `why`. `keep` is dropped (wiped) on every
  path. The existing notice handling of the result is unchanged.
- **`Result` with neither:** handled as today.
- **`NotSent`:** `auto = Sent` → `clear_pin_rejected_if_on` inline, then `auto = Idle`
  (releasing the guard), log `saved PIN: not used` why `not sent`, locked notice if the stretch
  is open, then a waiting dialog; `typed` → drop it.
- **Expiry** (a `sleep_until` arm on the earliest `since + attempt_limit`): `Sent` →
  as `MaybeTyped` (Decision 2, including the inline record write and the waiting dialog);
  `typed` → dropped. Either way `orphan = true` (Decision 15).
- **`Connected` / `Forget`:** `Connected` first clears that phone's `orphan` (a new session;
  Decision 15). Then spawn a chore: lock, read the record; if `pin_rejected` or the serial is in
  `rejected`, or the event is `Forget`: `forget`; on success `clear_pin_rejected(..,
  only_if_off = true)` and log `saved PIN: forgotten` (count), else `forget failed`. While that
  phone's `auto` is `Sent` the lock waits for the attempt's guard, so its own pre-written flag
  is never read as an owed delete (Decision 16); after a crash nothing holds the mutex and the
  flag deletes the item, as intended.
- **Dialog clicks** (notice action or tray `Request`): if the phone's `auto` is `Looking` or
  `Sent`, set `dialog_waiting` and log; otherwise as today. A dialog answer handed on sets
  `typed = Some(Typed { keep: view says remember_pin .then(|| pin.duplicate()), since })` and
  sends `PinFor { saved: false }`; a full channel drops both (wiped).
- **Dialog text:** `{remember}` = `. Lantern will remember it.` when the view's phone has
  `remember_pin` and `pin_allowed` passes, else empty (Decision 5).
- **Stretch end** (`Unlocked`, `Result ok`): as today; it does not clear `auto` or `typed` (their
  result may still come); `dialog_waiting = false`.
- **Shutdown:** a phone whose `auto` is `Sent` already has `pin_rejected` in its record (the
  pre-write, Decision 16): leave it set, write nothing (the delete is owed and retried at that
  phone's next `Connected` or stretch, like after a crash). Then abort `lookups` and `chores`
  (dropping the `JoinSet`s and the held guards), then close notices as today.
- **Folded minor:** `ask` reads the dialog's stdout in chunks into a fixed 64-byte buffer
  (`Pin`-wrapped); more than 64 bytes → the rest is read into the same buffer and discarded,
  and the answer is `Err(PIN_FORMAT)`. The buffer never reallocates.
- **Run loop:** `PinFor { saved: true }` that `send_unlock` doesn't send only logs (no "isn't
  connected" notice); `saved: false` behaves as today.

- [ ] **Step 1: Failing tests.**
  - Unit (`unlock.rs`): `auto_outcome_table` (every row above, including `(false, None)` and
    `(false, Some("something new"))` → `MaybeTyped`); `saved_failed_notice_texts` (`("The saved
    PIN didn't unlock A&B", "Lantern forgot it.")`, the summary raw); `save_after_only_clean_ok`;
    `attempt_limit_is_60_seconds`; `kdialog_prompt_asks_for_a_password` updated;
    `kdialog_prompt_is_escaped_rich_text` still gets `<qt>Enter the PIN for A&lt;B</qt>` with the
    option off (no literal `{remember}` left);
    `dialog_read_caps_at_64_bytes` (a prompt printing 200 digits → `Err(PIN_FORMAT)`; a
    test-only hook reports the buffer's capacity stayed 64).
  - Hub (`ipc.rs` tests): `send_unlock_not_sent_reports_not_sent` (no link, a link not locked,
    and a locked link whose helper receiver was dropped → `Ok(false)` and `LockEvent::NotSent {
    serial }`); `session_up_reports_connected`. Existing tests
    that read the lock channel skip `Connected`.
  - Run loop (`tests/ipc.rs`): `saved_pin_not_sent_shows_no_notice` (a `PinFor { saved: true }`
    for a phone that isn't live: the notifier stub is not called; with `saved: false` it is).
  - `tests/unlock.rs`: extend `Rig` with an optional fake Secret Service (`serve_secrets`), a
    scratch state dir with a record, `Saved { wallet: Wallet::at(&bus.address).with_limits(300
    ms, 600 ms), state_dir, attempt_limit }`, and a view whose phones carry `remember_pin`.
    Existing tests pass `None` and keep their assertions.
    - `saved_pin_unlocks_without_a_notice`: record `remember_pin`, item `s1` = `2468` → `Locked`
      → `PinFor { serial: "s1", saved: true }` with digits `2468`; no `Notify` within 1 s;
      `Result { ok: true, reason: None }` → still none.
    - `saved_pin_only_for_its_serial`: phones `s1`, `s2` both with the option; only `s1` has an
      item → `Locked s2` gives the notice for s2 and no PIN; `Locked s1` gives exactly one
      `PinFor` for `s1`.
    - `one_automatic_attempt_per_stretch`: `Result(false, "lock screen not reached")` → locked
      notice (`Enter PIN…`), item kept, record unchanged afterwards (the pre-written
      `pin_rejected` cleared again); more `Locked` in the same stretch →
      no PIN; `Unlocked`, then `Locked` → a new attempt.
    - `wrong_saved_pin_is_forgotten_record_first`: `Result(false, "wrong PIN")` → notice (`The
      saved PIN didn't unlock Test Phone`, `Lantern forgot it.`, action `Enter PIN…`); the
      fake's `on_delete` saw `pin_rejected: true` in the record; the item is gone; the next
      stretch hands on no PIN and shows the locked notice.
    - `maybe_typed_reasons_forget`: for `unlock not confirmed`, `unlock failed`, `something new`:
      record `pin_rejected`, item deleted, the `Couldn't unlock` notice, no PIN next stretch.
    - `untyped_reasons_keep_the_item`: for `lock screen not reached`, `lock state unknown`,
      `busy`: item kept, record unchanged afterwards (no `pin_rejected`), next stretch tries
      again.
    - `failed_delete_then_restart_sends_nothing`: `prompt_on_delete`; `wrong PIN`; stop the
      prompt; start a new `run` on the same state dir and fake → `Locked` → no PIN, notice,
      another `Delete` attempted.
    - `wallet_unavailable_falls_back_and_runs_no_prompt`: collection locked; item locked;
      `delay` 2 s; no fake at all → each: the locked notice within 1.6 s of `Locked`, no PIN, and the fake (when
      present) records no `Unlock` and no `Prompt`.
    - `two_items_for_one_serial_use_none`.
    - `typed_pin_saved_only_after_clean_ok`: option on, no item → notice → click → dialog
      `/bin/echo 1357` → `PinFor { saved: false }` → `Result(true, None)` → the fake has one item
      `1357` labelled `Lantern PIN for Test Phone`, `pin_rejected` removed. Variants with no
      `Create`: `Result(true, "already unlocked")`, `Result(false, "wrong PIN")`, the view's
      option off, a wireless serial.
    - `dialog_says_it_will_remember`: a `/bin/sh` prompt recording its args: with the option on
      the last arg is `<qt>Enter the PIN for Test Phone. Lantern will remember it.</qt>`, off
      `<qt>Enter the PIN for Test Phone</qt>`.
    - `click_during_automatic_attempt_waits`: after the saved `PinFor`, `request.ask("s1")` →
      no dialog `PinFor` within 500 ms; `Result(false, "lock screen not reached")` → the dialog
      runs and its `PinFor { saved: false }` arrives. Second case: no item, `delay` 300 ms;
      `request.ask("s1")` during the lookup → no dialog until the lookup ends `Absent`, then the
      dialog's `PinFor { saved: false }` arrives.
    - `rejection_is_recorded_before_shutdown` (`delay` 300 ms, limits 2 s / 10 s, so the delete
      chore is still running when the channel closes): after the saved `PinFor`,
      `Result(false, "wrong PIN")` then close the events channel at once → after `run` returns
      the record has `pin_rejected: true` (the chore was aborted, the record write was not).
      And: a saved `PinFor` handed on, then the events channel closed with no result → the
      record has `pin_rejected: true` (the pre-write, left set: Decision 16; nothing is written
      at shutdown) and the item is still there (the delete is owed to the next start).
    - `not_sent_keeps_the_item`: after the saved `PinFor`, `NotSent { s1 }` → locked notice,
      item kept, record unchanged afterwards (the pre-write cleared).
    - `rejected_is_written_before_the_hand_off` (Decision 16, A12 test 1): record
      `remember_pin`, item `s1` = `2468` → `Locked` → at the moment the `PinFor { saved: true }`
      is received, `read_record` already has `pin_rejected: true` (and `remember_pin`); the
      reject set is not involved (a `request.ask` after the `Result` below is not refused).
    - `ok_clears_rejected_and_keeps_the_item` (A12 test 2): then `Result(true, None)` → within
      1 s the record has no `pin_rejected` and still `remember_pin`; the fake still holds the
      item and recorded no `Delete`. Variant `Result(true, Some("already unlocked"))`: the same.
      Variant: the option switched off during the attempt (view off, `forget_pin_record`,
      `LockEvent::Forget { s1 }`, as the run loop does) → no `Delete` until the `Result`;
      `Result(true, None)` → the inline clear finds no `remember_pin` and leaves the flag, then
      the `Forget` chore deletes the item and its `only_if_off` clear leaves neither key.
    - `untyped_clears_rejected_and_keeps_the_item` (A12 test 3): `Result(false, "lock screen not
      reached")` → record without `pin_rejected`, item kept, no `Delete`, locked notice; the
      next stretch hands the PIN on again. Variants `lock state unknown`, `busy`, and
      `NotSent { s1 }` instead of a result.
    - `killed_mid_attempt_sends_nothing_and_forgets` (A12 test 4): the first `run` is aborted
      (its `JoinHandle::abort`, no events-channel close) right after the saved `PinFor`
      arrives; the record has `pin_rejected: true`, the item is still there. A fresh `run` over
      the same state dir and fake → `Locked s1` → no `PinFor` within 1 s, the locked notice,
      the fake records a `Delete` and holds no item, the record keeps `pin_rejected` (the
      option is still on). Second case without the first run: a record written by hand with
      `remember_pin` and `pin_rejected` and an item → the same.
    - `connected_during_an_attempt_deletes_nothing` (A12 test 5): after the saved `PinFor`,
      `Connected { s1 }` → no `Delete` within 500 ms; then `Result(true, None)` → after 1 s the
      fake recorded no `Delete` at all, holds the item, and the record has no `pin_rejected`.
      Contrast (same test): with `attempt_limit` 500 ms and no result, the expiry deletes the
      item (`MaybeTyped`), so the wait is on the attempt, not forever.
    - `record_write_failure_sends_no_pin` (A12 test 6): record `remember_pin`, item `s1`; after
      the record's `.lock` exists, `chmod 0500` the state dir's `devices` directory (a drop
      guard restores `0700`; skipped with a message when `geteuid() == 0`, where the chmod
      doesn't bite) → `Locked` → no `PinFor` within 1 s, the locked notice (`Enter PIN…`), the
      item kept, no `Delete`, log `saved PIN: not used` with `why = record not written`.
    - `late_result_is_not_credited_to_a_typed_pin` (Decision 15, A11 test 1; `attempt_limit`
      500 ms): record `remember_pin`, item `s1` = `2468` → saved `PinFor`; no result → expiry
      (`pin_rejected`, item deleted, `Couldn't unlock` notice); click → dialog `/bin/echo 1357`
      → `PinFor { saved: false }`; then `Result(true, None)` (the first attempt's late result)
      → within 1 s no `Create`, the record keeps `pin_rejected`, and the capture has `unlock
      result for no attempt` with its reason and nothing more. Variant (the helper still busy
      with the first attempt): after the typed `PinFor`, `Result(false, "busy")` then
      `Result(true, None)` → still no `Create` (the busy answers the typed PIN, the late ok is
      the orphan's). Variant (typed attempt expired): record `remember_pin`, no item → notice →
      dialog `/bin/echo 1357` → typed `PinFor`, no result for 500 ms (typed dropped, marker
      set); the test adds item `s1` = `2468`; `Unlocked`, `Locked` → saved `PinFor`; then a
      late `Result(false, "wrong PIN")` → item
      kept, no `pin_rejected` set by it, no notice; the saved attempt's own `Result(true, None)`
      then clears the pre-write.
    - `orphan_marker_ends_with_the_session` (A11 test 2; `attempt_limit` 500 ms): a saved
      attempt expires (marker set); `Unlocked { s1 }`, `Connected { s1 }` (a new session), then
      `Locked s1` → notice (the PIN was forgotten), click → dialog `/bin/echo 1357` →
      `Result(true, None)` → the fake holds one item `1357`, the record has no `pin_rejected`.
    - `remove_after_a_queued_save_leaves_no_item` (Decision 14, A10; `delay` 300 ms, limits 2 s
      / 4 s): option on, no item → dialog `/bin/echo 1357` → `Result(true, None)` → once the
      fake has recorded the save's `ReadAlias` (its record read is done), do what Remove does:
      `forget_pin_record` and clear the fake's items (the undo's own delete), then send
      `LockEvent::Forget { s1 }` (the run loop's Decision 14 call) → after 3 s the fake holds no
      item, its calls show the save's `Create` before the last `Delete`, and the record has no
      `remember_pin`.
    - `no_result_within_attempt_limit_counts_as_unconfirmed` (`attempt_limit` 500 ms):
      `pin_rejected`, item deleted, `Couldn't unlock` notice.
    - `forget_event_deletes_and_clears_rejected_when_off`; `connected_tidies_a_rejected_item`
      (`pin_rejected` + item, `remember_pin` on → `Connected` deletes the item and keeps
      `pin_rejected`).
    - `off_during_lookup_sends_nothing` (`delay` 300 ms, limits 2 s / 4 s: switch the view's
      option off during the lookup → no PIN, notice); `stretch_ended_during_lookup_wipes_the_pin`
      (`Unlocked` during the lookup → no PIN, no notice).
    - `pin_never_logged_on_wallet_paths`: capture over found / wrong / save / forget / timeout
      with PIN `86420975`: no captured line and no `Debug` of any `LockEvent` or `PinFor`
      contains `86420975`.
    - `shutdown_with_a_hung_wallet_ends_promptly` (`delay` 30 s, limits 20 s / 25 s): close the
      events channel during the lookup → `run` returns within 1 s.
  - `tools/test_device_test.py`: `test_wallet_count` for a pure `parse_search_items(out)`
    (busctl `--json=short` output of `SearchItems` → number of unlocked + locked paths; a
    non-JSON or wrong-shaped line → None); `test_item_43_registered` (in `ITEMS` as 43,
    `MANUAL`, `STEPS` present, refuses `--nested`).
- [ ] **Step 2: Run them; they fail.**
- [ ] **Step 3: Implement** the flow above in `unlock.rs`, the hub events and the run-loop
  changes. Then item 43 `saved_pin_unlocks` in `device_test.py` (manual, Motorola only, real
  bus, refuses `--nested`, a locked desktop and the PC's Do Not Disturb (`Inhibited`, as the
  notification items read it), and lists itself in the suite's locked-desktop warning),
  following `references/device-acceptance.md` §8:
  - Preconditions: `SERIAL == "ZD222LMDFV"`, settle, `wait_ready`; `tray_name()` taken after
    any restart; the phone's row and `remember_row`; the row must be **off** (else refuse:
    "switch Remember … off first"); clipboard sync on (else refuse: steps 2 and 3 start their
    stretch with a PC copy); the default collection's `Locked` property (`busctl --user
    --json=short get-property org.freedesktop.secrets
    /org/freedesktop/secrets/collection/kdewallet org.freedesktop.Secret.Collection Locked`)
    reads false (else refuse "KDE Wallet is locked: open it, or the item only shows the
    fallback"), read before any `SearchItems`; `wallet_count(SERIAL)` (a `busctl --user --json=short
    call org.freedesktop.secrets /org/freedesktop/secrets org.freedesktop.Secret.Service
    SearchItems a{ss} 2 application lantern serial <S>`, paths only; never `GetSecret`, never a
    monitor) must be 0, else refuse.
  - 1: click the row on; wait for toggle 1 and the record's `remember_pin`.
  - 2: lock (`KEYCODE_SLEEP`, `deviceLocked=1`), copy a tag on the PC; `Unlock your <name>`
    within 13 s (`NotifyMonitor`, which watches only `org.freedesktop.Notifications`); `>>>`
    Sahaj clicks **Enter PIN…** and types the PIN (the dialog says "Lantern will remember it");
    wait `deviceLocked=0` (manual deadline), then journal `saved PIN: stored` within 15 s
    (`Abort` with "the wallet refused without a prompt: see the run sheet" on `saved PIN: not
    stored`), then `wallet_count == 1`.
  - 3: lock again, copy a new tag; journal `saved PIN: handed to the session` within 15 s,
    `deviceLocked=0` within 15 s of it, journal `unlock result … ok=true`; the tag reaches the
    phone clipboard as item 21 checks it; then, after that unlock, no `Unlock your` / `Couldn't
    unlock` / `didn't unlock` Notify since step 3 began (the negative check made after the
    positive event).
  - 4 (G9): first check the journal since step 3 began has `unlock result` after its last
    `saved PIN: handed to the session` (no attempt in flight; else `Abort`: a restart during
    an attempt forgets the PIN by design, Decision 16); lock, `systemctl --user restart
    lanternd`, `wait_ready`; journal `saved PIN: handed to the session` and `deviceLocked=0`
    within 20 s of ready; no unlock Notify since the restart.
  - Cleanup (`cleanup_block`, each step guarded): PC clipboard back; take the tray name again;
    click the row off if it is on; journal `saved PIN: forgotten`; `wallet_count == 0` (report
    a non-zero count as a FAIL with "delete it in KDE Wallet Manager"); the record has neither
    key.
  - `STEPS["saved_pin_unlocks"]`: keep the Motorola at hand and unlocked; type the PIN once,
    only when step 2 prints `>>>`; after that Lantern unlocks it by itself twice; a mistyped
    PIN costs one attempt as in item 21; nothing to answer.
- [ ] **Step 4: Run** the host tests (also `tests/unlock.rs` 3 times: no flake), lints, the
  capture test 200 times filtered (`cargo test --offline -p lantern --test unlock
  pin_never_logged -- --test-threads=1` in a loop), the suite self-tests and syntax; all pass,
  fingerprint clean.
- [ ] **Step 5: Commit** `feat(unlock): unlock with the saved PIN once per stretch, forget it on
  any typed failure before deleting, save a typed PIN after a clean ok; item 43`.

---

**Amendments after the first build of Task 3 (2026-11-23; where they differ from the rules above they win).**

- **(a) A save never drops an owed delete (design A14).** The task that saves a typed PIN clears
  `pin_rejected` with `companion::clear_pin_rejected_if_on` (only while `remember_pin` is still
  set), not unconditionally. Why: typed PIN unlocks, the save task reads the option as on; he
  unticks the row or clicks Remove (record: `pin_rejected`, no `remember_pin`); the save stores
  the item and cleared the flag; the following delete fails (wallet locked meanwhile); the item
  stayed in the wallet with nothing owed. Test (must fail first):
  `save_after_untick_keeps_the_delete_owed`: with the fake's delete failing, after the sequence
  above the record still has `pin_rejected: true`, and a later `Connected` deletes the item.
- **(b) The save re-checks the option.** Once the save task holds that phone's wallet queue it
  reads the record again and stores nothing when `remember_pin` is no longer set (journal:
  `saved PIN: not stored (option off)`). Test (must fail first):
  `save_queued_before_untick_stores_nothing`: the option is switched off while the save waits on
  the queue; no `CreateItem` reaches the fake.

**Amendments after Task 3's review (2026-11-23; where they differ from the rules above they win).**

- **(c) A new session ends the old session's attempts (design A15).** At `Connected` for a phone,
  every attempt of that phone still in flight belongs to a session that can no longer answer:
  a saved-PIN attempt in `Auto::Sent` takes the "maybe typed" path at once (the PIN is
  forgotten, the queue guard released, a waiting dialog opened) and a typed PIN awaiting its
  result is dropped unsaved. Neither arms the late-result marker. The marker is armed only by a
  60 s expiry with no `Connected` since the hand-off. Why: a cable blip mid-attempt let the
  expiry arm the marker after `Connected`, and the new session's first real result was swallowed
  (a typed PIN's clean `ok` not saved, a wrong PIN shown no notice).
- **(d) The marker never re-arms itself.** When the marker swallows a non-`"busy"` result while a
  typed PIN awaits its result, that typed PIN is dropped unsaved, so its expiry can't arm the
  marker again.
- **(e) One attempt in flight per phone, typed ones included.** A dialog click (notice or tray)
  while a typed PIN awaits its result waits like a click during a saved-PIN attempt; its dialog
  opens when that result (or its expiry) is handled. A result is never credited to a PIN typed
  after the one it answers. Why: a second dialog replaced the pending PIN, and in a short window
  the first PIN's `ok` saved the second PIN's digits, which the next lock would then type.
- **(f) No lock event is dropped.** The hub hands lock events to the prompt on an unbounded
  channel (they are edges: per lock, per attempt, per session start, never per message). No
  `Locked`, `Unlocked`, `Result`, `NotSent`, `Connected`, `Reopen` or `Forget` can be lost to a
  full queue. No lock event carries a PIN. The prompt-to-run-loop `pins` channel stays bounded.
- **(g) Riders:** a save's completion removes the phone from the in-memory reject set only when
  no rejection of that phone was recorded since the save was spawned; `PhoneLock::auto_done` is
  removed; `send_unlock`'s full-queue paths (`HelperWedged`, the queue closing during the wait)
  have tests that see `NotSent` and a wiped PIN; the dead-bus `undo-setup` CLI test asserts its
  `adb` stub marker.
- **(h) Device item 43** is corrected as ruled in the fix round's findings file (the result of
  each automatic attempt is awaited before any "no notice" check; the option is off and the
  wallet item gone on every exit path).
- Not changed: the shutdown-time forget after an undo stays best effort (design A10).

**Amendments after Task 3's re-review (2026-11-23; where they differ from the rules above they win).**

- **(i) A PIN reaches only the session it was asked for (design A16).** The hub gives the prompt
  each session's number (its per-phone session counter) with `Connected`. Every PIN the prompt
  hands to the run loop, saved or typed, carries the number of the session whose stretch it was
  asked in. `send_unlock` sends it only while that phone's live session has that same number;
  otherwise it wipes the PIN, sends no frame and emits `NotSent`. A `NotSent` (or any result) for
  a phone with no attempt in flight changes nothing: it clears no `pin_rejected` and touches no
  item. Why: a cable blip during the wallet lookup, with the prompt handling the lookup before
  the queued `Unlocked`/`Connected`, let a PIN meant for the old session be typed into the new
  one after rule (c) had ended its attempt; its result was then credited to a PIN typed later.
- **(j) Riders:** the comment on the lock-event channel says the truth (`Unlocked` and `Result`
  go out once per helper frame; growth is bounded only by the helper's frame rate while the
  prompt is stalled); a prompt that is gone is logged once, not per event.
- **(k) Device item 43's failure texts never print a toggle.** A dbusmenu `clicked` flips the
  row, so no command that clicks the Remember row is ever printed. A leftover is reported only
  after the final backstop has run, in words: which is left (the row on, or a wallet item) and
  what removes it (untick the row in Lantern's tray, after plugging the phone in when its row is
  not listed; an item left with the row off is deleted by lanternd at that phone's next
  connection, or by ticking and unticking the row once). The backstop waits (bounded) for
  lanternd's delete to be confirmed before it counts wallet items and before the final
  cleanup's restart.

- **(l) A "not sent" names the PIN it refused (design A17; second re-review).** `NotSent`
  carries the session number that was stamped on the PIN the run loop refused. The prompt
  applies a `NotSent` only to an attempt or a pending typed PIN of that phone with that same
  stamp; any other `NotSent` changes nothing (no `pin_rejected` cleared, no attempt ended, no
  typed PIN's tracking dropped, rule (e)'s wait untouched) and is logged at debug level with
  the serial and both numbers. Why: after rule (i), a refusal of an old session's PIN arrived
  while the new session's saved PIN was being typed; it cleared `pin_rejected` and ended that
  attempt, so a wrong saved PIN was kept and sent again in the next stretch.

**Amendments after the final whole-branch review (2026-11-23; where they differ from the rules
above they win).**

- **(m) Every hand-off has its own number (design A18; closes B-R3-1).** The prompt numbers each
  PIN it hands to the run loop (a counter of its own, never reused in a run). The number travels
  with the PIN, is kept with the saved attempt and with the typed PIN awaiting its result, and
  the hub echoes it unchanged in the "not sent" answer next to the session number. The hub
  still decides by the session number only. The prompt applies a "not sent" only to the attempt
  or pending typed PIN with that hand-off number; the session number no longer decides that.
  Why: two lock stretches of one session share the session number, so a late "not sent" for an
  earlier typed PIN could land on a saved attempt that was really sent: its `pin_rejected` was
  cleared, its "wrong PIN" counted for nothing, and the rejected PIN was sent again.
- **(n) A PIN waits briefly for the run loop instead of being dropped.** The queue to the run
  loop keeps one slot. A saved or typed PIN that finds it full waits up to 2 s for it; only then
  does it take the existing "busy" path (saved) or the existing drop (typed). Why: two phones
  locking in the same moment (a PC copy with clipboard sync) left the second with no automatic
  attempt for the whole stretch.
- **(o) A forget that was asked for is owed until it is confirmed (design A19).** The prompt's
  forget (untick, Remove, after an undo) sets `pin_rejected` in the record, when the record
  exists, before it deletes, under the per-phone queue; the existing rules clear it once the
  delete is confirmed and the option is off. Remove from the tray no longer clears the key
  outside that queue in a way that can lose a later item. Why: a typed PIN's save landing after
  Remove's own delete, followed by a forget that met a closed wallet, left an item with nothing
  on record to delete it.
- **(p) Only the default wallet, and never started by Lantern (design A20).** Items are searched
  with the default collection's own `SearchItems`, at the collection whose `Locked` was just
  read; no call searches all collections. Every Secret Service call is sent with the
  no-auto-start flag; a service that is not running is "no secret service".
- **(q) An unreadable record does not hide a saved PIN from Remove.** When a phone's record file
  exists but cannot be read, Remove and `lantern undo-setup` still try the wallet delete and
  report its outcome.
- **(r) Device item 43:** its cleanup and the final backstop count wallet items only after
  reading the default collection unlocked (else the existing "may still be there" line); every
  `busctl` call to the Secret Service passes `--auto-start=no`; its instructions tell him not to
  unlock the phone himself once the suite has locked it; a self-test fails when the "row is
  off" guard is removed.

### Task 4: Docs, `acc.py saved-pins` and the acceptance run sheet

**Files:**
- Modify: `docs/protocol.md` ("Lock rules" PIN rules), `README.md` (the unlock section and
  "What it does to your phone"/privacy lines), `docs/HANDOFF.md`, `tools/device_test.py`
  (docstring: 43 items, item 43 and the item 20 addition), `tools/acc.py`,
  `tools/test_acc.py`

- [ ] **Step 1: Docs.**
  - `protocol.md`: replace "lanternd sends a PIN only on a user's click (…), only to the phone
    whose notice or row was clicked and only while its stretch is open, and only once per answer;
    it never retries" with: a PIN is sent only (a) on a user's click as before, or (b) for a
    phone whose "Remember PIN" option is on, once per locked stretch from the desktop's Secret
    Service, only to the phone whose serial the item was saved under, only while its stretch is
    open; a saved PIN the phone rejected, or whose result was not confirmed (`"unlock not
    confirmed"`, `"unlock failed"`, an unknown reason, or no result within 60 s), is forgotten
    before anything else and never sent again. Add the three rules of Decisions 14–16: the
    record is marked `pin_rejected` before a saved PIN is sent and cleared only by an unlock
    or an untyped end, so a lanternd that stops or crashes mid-attempt forgets the PIN (he
    types it once more), and an owed delete is never retried while that phone's own attempt
    is in flight; an `unlock_result` that arrives after an attempt's 60 s limit belongs to no
    attempt (logged, nothing saved or forgotten; a `"busy"` reply doesn't count as it); and
    Remove / undo-setup also forget the item after any save still queued for that phone.
    "No change on the wire" stays true: the same
    `unlock`/`unlock_result`. Add one line: lanternd keeps the PIN only in the Secret Service
    (plain session over the user's own session bus) and never logs it. Also extend the sentence
    after the reason table (the one that starts `lanternd shows "That PIN didn't unlock
    {name}" only for`): for a saved PIN, `"wrong PIN"` shows "The saved PIN didn't unlock {name}" /
    "Lantern forgot it.", a maybe-typed outcome the "check the phone" text, and an untyped one
    the plain "Unlock your {name}" notice, each with **Enter PIN…**.
  - `README.md`: the unlock section's "Lantern never stores" sentence becomes the new rule; add
    "Remember {phone}'s PIN" (where it is stored, how to forget it: untick, Remove, or delete
    `Lantern PIN for …` in KDE Wallet Manager; that any program running as him can read it, as
    for his Wi-Fi passwords; one failed attempt if the PIN changed on the phone; a lanternd
    stopped or crashed while it is unlocking the phone forgets the PIN, and he types it once
    more).
  - `HANDOFF.md`: "Where things stand" gets Plan 7 on `plan7-saved-pin` (on top of the unmerged
    `plan6-notifications`; merge order Plan 5, Plan 6, Plan 7); "Plan 7 decisions" (1–16
    above, 14–16 citing design A10–A12); remove the folded minor (64-byte dialog buffer); add Plan 7's deferred minors from
    the ledger; "Still unverified" gets the facts in Step 4; the tray row id `100n+3` in
    Layout; "Next".
- [ ] **Step 2: `tools/acc.py saved-pins <serial>…`** (read-only: add it to `READ_ONLY`):
  first reads the `kdewallet` collection's `Locked` property and prints `wallet: open` /
  `wallet: LOCKED` / `wallet: UNKNOWN`; only when open, prints `<serial>: N saved` per serial
  from `SearchItems` (it counts the returned paths and prints only the count: never a path,
  label or secret; never `GetSecret`, never a monitor), `UNKNOWN` when busctl fails or the
  output doesn't parse; exit 0 only when the wallet read open and every count was read.
  Self-tests in `test_acc.py` with a fake `busctl` on a scratch PATH (recording argument
  vectors): the exact argument vectors, counts 0/1/2, a locked wallet (no `SearchItems` call),
  an error exit, garbage output, and no path from the fake's output in what it prints.
- [ ] **Step 3: Write the run sheet** into HANDOFF as "Plan 7 device acceptance (pending)",
  following `references/device-acceptance.md` §9 (paste its rules into this task's dispatch and
  its reviewer's named risks). It runs after the Plan 5 + Plan 6 sheet, in the same desk session
  if he likes. Per step: command, what he sees, whether he acts, whether a PIN is asked and what
  a wrong one costs, what to do when it fails.
  0. **Tell Sahaj first what the sheet can cost on the Motorola:** he types its PIN once in
     item 43 and once more in step 5 (only if he agrees to step 5); Lantern's automatic
     attempts (two in item 43, one in step 5) send only a PIN the phone accepted minutes
     earlier in the same run, so they cost no failed attempt unless the PIN on the phone
     changes during the run. Each of his own mistypes costs one attempt toward the lockout, as
     in item 21 (a successful unlock resets the phone's count); step 6's deliberately wrong
     saved PIN is not run. The Plan 5 + 6 sheet's item 21 already includes one deliberate wrong
     PIN.
  1. **Before installing:** the Plan 5 + 6 sheet's step 1 records stand; add `python3
     tools/acc.py --dir ~/lantern-acceptance saved-pins ZD222LMDFV 20e9318` (expect `wallet:
     open` and 0 each; `wallet: LOCKED`: stop, item 43 would only show the fallback).
  2. **Install** the Plan 7 build (`python3 tools/build.py install`); nothing changes until a
     row is ticked.
  3. **Item 20 on the Xiaomi** (Pass A already includes it): the Remember row is present.
  4. **Item 43 on the Motorola** (both Do Not Disturbs read first, §9: `acc.py zen ZD222LMDFV`
     and the PC's `Inhibited`): `python3 tools/acc.py --dir ~/lantern-acceptance run --log
     item43.log -- env LANTERN_SERIAL=ZD222LMDFV python3 -u tools/device_test.py --manual
     --only 43`, in the background with a `>>>` watcher on `item43.log` (the Plan 5 + 6
     sheet's way of running a manual item). Give him its steps in one message. He types the
     PIN once. Watch for `saved PIN: not stored … a wallet prompt is needed`: that answers the
     open fact below (the design then needs a decision from him; nothing was saved and nothing
     popped up).
  5. **Optional, only with his OK — reboot:** tick the row again and unlock once by the dialog
     (he types the PIN; journal `saved PIN: stored`). Write both as exact steps: who ticks the
     row (he does, in the tray) and the command that starts the locked stretch whose dialog he
     answers (for example `adb -s ZD222LMDFV shell input keyevent KEYCODE_SLEEP`, then a PC
     copy, as item 43 does). Then, as the Plan 5 + 6 sheet's optional
     reboot step does it for the Xiaomi: `acc.py disconnect ZD222LMDFV`, `acc.py reboot
     ZD222LMDFV` (refuses unless lanternd lists it `off` and it is released), `acc.py mark
     reboot`, `acc.py connect ZD222LMDFV`. Run `disconnect` only after the journal shows
     `saved PIN: stored` and no `saved PIN: handed to the session` without a later `unlock
     result`: a session ended mid-attempt leaves `pin_rejected` set and the PIN is forgotten
     by design (Decision 16), and the step then only shows the notice. Expect after `connect`, with no PIN from him:
     journal `saved PIN: handed to the session` and `unlock result … ok=true` (the first unlock
     after boot needs the PIN, which is what is saved). Then untick the row, `acc.py saved-pins
     ZD222LMDFV` = 0, and put the Motorola's on/off choice back as step 1 recorded it (no
     `connect` left behind for a phone that wasn't live: the Plan 5 + 6 sheet's 9b rules).
     `NOT BOOTED`: ask him to look at the phone, never `adb reconnect`. Skipped → recorded as
     unverified.
  6. **Not on the phone by default:** a wrong saved PIN costs one real failed attempt toward
     the lockout; the host tests cover it. Only if he asks.
  7. **Restore:** both rows as found at step 1 (off), `acc.py saved-pins` 0 for both, the
     Plan 5 + 6 restore as written.
- [ ] **Step 4: Open facts** for HANDOFF "Still unverified" and the sheet's "check while you're
  there":
  - whether `CreateItem` into `kdewallet` (and `Item.Delete`) needs a prompt while the wallet is
    open (step 4 answers it; Lantern fails safe either way);
  - whether ksecretd shows anything for `SearchItems`/`ReadAlias`/`Properties.Get` while the
    wallet is locked (Lantern never calls `Unlock`; reading it requires locking his wallet, so
    it stays unverified unless he wants to try);
  - whether the wallet locks itself after idle or suspend on this PC (then the fallback notice
    shows);
  - whether ksecretd is up before lanternd's first connection at login;
  - the helper attempt's duration against `ATTEMPT_LIMIT` (60 s): typically a few seconds, but
    from the code the worst case is about 50 s (`Unlocker.unlock`: a lock read, the focus dump
    and a second lock read, each `dumpsys` bounded at 3 s, plus 1.5 s of waits, then 12 polls of
    250 ms each with a read of up to 3 s); an attempt over the limit only forgets the PIN, and
    its late result is logged and otherwise ignored (Decision 15);
  - the first unlock after a phone reboot with the saved PIN (step 5).
- [ ] **Step 5:** Run the host tests, `python3 tools/build.py all`, both suite self-tests and
  syntax. Expected: PASS, fingerprint clean.
- [ ] **Step 6: Commit** `docs: Plan 7 saved PIN (protocol lock rules, README, HANDOFF
  decisions and the Plan 7 acceptance run sheet); acc.py saved-pins`.
- [ ] **Steps 7+ (acceptance, with Sahaj, after the final review):** run the sheet. Record
  results in HANDOFF in a separate docs commit.
