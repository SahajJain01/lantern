# Lantern — saved phone PIN, automatic unlock (design)

Date: 2026-11-22 · Status: approved by Sahaj 2026-11-22 (amendments A1–A13 from planning below) · Builds on Plan 4a (unlock prompt),
Plan 4c (per-phone stretches, G9 prompt at connect) and Plan 6 (branch `plan6-notifications`,
still awaiting device acceptance). Branch: `plan7-saved-pin` from `plan6-notifications`.

## Intent

Today a PIN-locked phone (the Motorola) makes Lantern show "Unlock your <phone>" and wait for
Sahaj to type the PIN into a KDE dialog: at every connection (G9), after every reboot, and
whenever he locked the phone by hand and something on the PC then needs it. Sahaj wants to give
Lantern a phone's PIN once and never be asked again. The second reason is the planned MCP
server (a later design): an AI agent working through Lantern's windows, possibly while he is
away, must not stall on a locked phone.

**This reverses a Plan 4a anti-goal** ("the PIN is stored anywhere"), deliberately and at
Sahaj's request (2026-11-22). The new rule: the PIN is stored only in the desktop's secret
store (KDE Wallet), only for a phone where he turned it on, and nothing Lantern exposes can
read it back.

## Goals

1. **Remember a phone's PIN on request.** Per phone, off by default.
2. **Unlock by itself whenever the lock gets in the way**, with or without Sahaj at the PC
   (his decision: "whenever it's locked"): at connect (G9's `locked{session}`), after a
   reboot, and on a blocked copy or open (`locked{clipboard|open}`), plus any reason a later
   plan adds (the MCP agent). On success nothing is shown.
3. **Never cost him a lockout.** One attempt per locked stretch with the saved PIN; a saved
   PIN the phone rejects is deleted at once, and Lantern falls back to today's prompt.
4. **Forget on request**, and when the phone is removed from Lantern.

## Non-goals

- Patterns, letter passwords, biometrics (unchanged from Plan 4a).
- Keeping the phone unlocked when nothing needs it. If Sahaj locks the phone by hand, Lantern
  leaves it locked until a lock event (above) arrives (decided 2026-11-22: "leave it locked
  until needed", so Lantern never fights him over his own phone). Note that a PC copy is such
  an event while clipboard sync is on.
- Protecting the PIN from other programs running as Sahaj's own user. Any of them can ask the
  Secret Service for it, as they can for his Wi-Fi passwords. The wallet guards against other
  users and a copied disk, not against his own session.
- The MCP server itself.

## Anti-goals (failure even if it works)

- The PIN in any Lantern file (settings, device records, journal, state), log line, error
  string, `Debug` output, process argument, notification, `lantern status`, or any IPC reply.
- Any Lantern command, window IPC message or future MCP tool that returns the PIN or hands it
  to a caller. Callers may only cause an unlock attempt.
- Automatic retries: never a second attempt in the same stretch with the saved PIN, and never
  the saved PIN after the phone rejected it once.
- The saved PIN sent to a different phone than the one it was saved for.
- A blocking wait: lanternd stalling (or a wallet prompt popping up) because the wallet is
  slow, locked or absent.

## Approaches considered (Sahaj chose 1)

1. **Secret Service over D-Bus (`org.freedesktop.secrets`)**, chosen. On this PC `ksecretd`
   provides it, backed by KDE Wallet, so the item shows in KDE Wallet Manager where Sahaj can
   see and delete it. lanternd already depends on `zbus` 5, so there is no new crate. Cost: the
   encrypted transfer mode (`dh-ietf1024-sha256-aes128-cbc-pkcs7`) needs crypto crates that are
   not available offline here, so the session is `plain` and the secret crosses the session
   bus unencrypted. That bus is local to his login, and any same-user process could fetch the
   item anyway (non-goal above). Consequence: no test or suite bus monitor may ever watch
   `org.freedesktop.secrets` (today's suite monitors only `org.freedesktop.Notifications`).
2. KDE's own wallet API (`org.kde.kwalletd6`): KDE-only, and a first access can pop a
   "Lantern wants to access the wallet" dialog. It has the same plain transfer and no advantage.
3. Lantern's own encrypted file: dropped. The key would have to live on the same PC, and the
   PIN would then be in a Lantern file.

Ruled out: keeping the PIN on the phone (useless while it is locked) and passing it through a
script or command line (visible in `ps`).

## How (decided)

### Storage

- One Secret Service item per phone in the `default` collection (alias lookup
  `ReadAlias("default")`). Attributes `application = "lantern"`, `serial = <serial>`; label
  `Lantern PIN for <phone name>`; content type `text/plain`; value = the digits. A write
  replaces the item (`CreateItem` with `replace = true`).
- Item lookup by `SearchItems({application, serial})`. More than one match counts as "none"
  (it is logged and never guessed between). The value is checked with `Pin::parse` (4–16
  digits) like a typed PIN, and a value that fails is treated as absent and deleted.
- **No prompts.** If the collection or item is locked, or any call needs a `Prompt`, Lantern
  does not run the prompt. It treats the PIN as unavailable this time and falls back to
  today's notice. Every Secret Service call has a 5 s timeout, the same as `Notify`.
- **What lives in the device record** (`devices/<serial>.json`, non-secret):
  - `remember_pin: true` when Sahaj turned the option on for that phone (omitted when false).
  - `pin_rejected: true` (omitted when false): the saved PIN must not be used again (see
    "Unlocking with it"). It is written **before** the item's delete is attempted, so a failed
    or timed-out delete (wallet locked, slow, gone) can never let a rejected PIN be sent again,
    across lanternd restarts too. It is cleared only when a typed PIN unlocks the phone and is
    saved over the old item. An item found while it is set is deleted (best effort) and never
    read for an unlock.
  - The record never says whether an item exists; that is only read from the wallet.
- **Only USB serials** (my call): the option is refused (tray row disabled, with the reason in
  its tooltip or label) for a serial containing `:` (wireless adb / `IP:port`, which another
  phone can take later) and for serials known to be generic (`0123456789ABCDEF` and the like,
  a short list in code). Lantern runs over USB today; binding the PIN to a phone-side identity
  waits for the Wi-Fi/Tailscale transport plan.
- The bytes read from the bus go into a `Pin` at once, and every intermediate buffer Lantern
  owns is wiped. zbus's own message buffers can't be wiped; that is accepted and named in
  the plan's review risks.

### Turning it on and off (tray)

- A per-phone tray row **Remember PIN** (a checkbox) in that phone's slot, next to its other
  rows. It writes `remember_pin` in the record.
- **On:** nothing is stored yet. The next time Sahaj types that phone's PIN in Lantern's dialog
  and the helper answers `unlock_result{ok:true}` with no `reason` (the digits really unlocked
  the phone; not `"already unlocked"`), lanternd saves that PIN. So only a PIN the phone
  accepted is ever stored. While the option is on and nothing is saved, the dialog's text says
  so: "Enter the PIN for <phone>. Lantern will remember it."
- **Off:** deletes the phone's item (Sahaj's choice is the off switch; a failed delete is
  logged and retried at the next connection while the option stays off).
- **Remove Lantern from a phone…** (undo-setup) and `lantern undo-setup` delete the item too.
- Sahaj deleting the item in KDE Wallet Manager is respected: the option stays on, and Lantern
  asks once more at the next lock and saves the PIN again.

### Unlocking with it

- On a phone's `Locked` event (any reason) that opens a stretch, the unlock prompt first checks
  whether the phone's record has `remember_pin`. If it does, the prompt reads the wallet item.
  - **Found:** it sends `unlock{pin}` to that phone's session exactly as a dialog answer would
    (same serial pinning, same stretch check, wiped after the send). No notice is shown unless
    the attempt fails.
  - **Not found / unavailable / timed out:** today's flow: the "Unlock your <phone>" notice.
- **Results of an automatic attempt:**

  | helper result | Lantern does |
  |---|---|
  | `ok` (any reason) | nothing visible; the stretch ends as today |
  | `"wrong PIN"` | sets `pin_rejected`, deletes the item (keeps `remember_pin` on), shows "The saved PIN didn't unlock <phone>. Lantern forgot it." with **Enter PIN…** |
  | `"unlock not confirmed"` | digits were typed but the result is unknown, so it is handled like a rejection for safety: sets `pin_rejected`, deletes the item, shows today's "Couldn't unlock <phone>" text (check the phone) with **Enter PIN…**. Not reported as his error. The next PIN he types that unlocks the phone is saved again. |
  | `"lock screen not reached"`, `"lock state unknown"`, `"busy"`, `"unlock failed"` | nothing was typed: keeps the item; shows today's notice with **Enter PIN…**; no automatic retry in this stretch |

  The next stretch tries the saved PIN again only after an outcome where nothing was typed.
  An attempt whose digits reached the keyguard without a confirmed unlock is never repeated
  with the same saved PIN, so a slow lock read can't hide a wrong PIN and pile up attempts
  toward a lockout.
- At most **one automatic attempt per stretch**, tracked per phone next to `stretch`/`ended`
  in `PhoneLock`. A dialog the user opens in the same stretch works as today.
- The protocol's "lanternd sends a PIN only on a user's click" rule becomes: only on a user's
  click, or once per stretch from the wallet for the phone the item was saved for (matched by
  serial). No change on the wire: same `unlock{pin}`, same `unlock_result`. The helper is not
  changed.

### Status and IPC

- `lantern status` gains nothing that reveals a PIN. Whether a phone has a saved PIN is shown
  only by the tray checkbox's state (the record flag, not the item).
- No new daemon command. A future MCP tool may request "unlock this phone", which reaches the
  same `Locked`-driven path. It never gets the PIN.

## Tests and checks (shape, not the plan)

- Host tests never touch the real wallet: a fake Secret Service on a private bus (the
  isolation reference already requires a dead or private bus). Cases: found → one `unlock`,
  no notice; `"wrong PIN"` → item deleted and failed notice; each other reason → item kept,
  notice, no second send in the stretch; `"unlock not confirmed"` → never sent again;
  `pin_rejected` written before the delete, and a failed delete plus a lanternd restart still
  sends nothing; a `:` serial can't turn the option on; locked collection / prompt required / timeout →
  plain notice and no prompt run; two items for one serial → none used; a saved PIN for phone
  A never sent to B; saving only after a typed PIN's clean `ok`, never after
  `"already unlocked"`; option off deletes; undo-setup deletes.
- The PIN never in logs: the existing capture-and-grep tests extend to the wallet paths
  (fake returns a recognisable PIN; no log line contains it).
- Device acceptance on the Motorola: turn the option on, unlock once by the dialog (saved),
  lock with `KEYCODE_SLEEP`, trigger a copy, and see an unlock with no notice; reconnect
  (G9) with no prompt; reboot the phone and see Lantern unlock it at connect. A wrong saved
  PIN costs one real failed attempt toward the lockout counter. If the plan tests it on the
  phone, Sahaj is told first; a host test with the fake covers the logic either way.

## Amendments from planning (2026-11-22; these win over the text above)

Accepted from the plan writer's reading of the code. Numbers refer to "Decisions made in this
plan" in `docs/superpowers/plans/2026-11-22-lantern-saved-pin.md`.

- **A1 (decision 1).** `"unlock failed"` and any reason Lantern doesn't know are "maybe
  typed": the helper returns `"unlock failed"` for any throw inside the attempt, which can
  come after digits or ENTER. They are handled like `"unlock not confirmed"` (set
  `pin_rejected`, delete the item). Only `"lock screen not reached"`, `"lock state unknown"`
  and `"busy"` keep the item.
- **A2 (decision 2).** An automatic attempt lanternd never sent keeps the item. One that was
  sent and got no `unlock_result` within 60 s is "maybe typed": the PIN is forgotten.
- **A3 (decisions 3, 4, 11).** `pin_rejected` also means "forgotten on request": unticking
  the row, Remove and `lantern undo-setup` write it (and drop `remember_pin`) before the
  delete. It is cleared by a typed PIN that is saved, and also once a delete is confirmed
  while the option is off. An owed delete is retried at each session start and each stretch
  start of that phone, only while `pin_rejected` is set.
- **A4 (decision 5).** The dialog says "Lantern will remember it." whenever the option is on,
  and every typed PIN that cleanly unlocks the phone with the option on is saved over the old
  item (this also covers a PIN changed on the phone).
- **A5 (decision 6).** A save deletes every existing match first, then creates the item.
- **A6 (decision 7).** After a saved-PIN attempt where nothing was typed, the notice is
  today's "Unlock your <phone>" with **Enter PIN…**; the reason goes to the journal only.
- **A7 (decision 8).** One attempt in flight per phone: a dialog click during a saved-PIN
  lookup or attempt waits until that attempt ends.
- **A8 (decision 10).** Serials that can't enable the option: containing `:` or `._adb-tls-`
  (mDNS wireless adb has no `:`), starting `emulator-`, a short list of generic serials, or
  empty.
- **A9 (decisions 12, 13, and the plan's bounds).** Wallet operations for one phone run one
  at a time in start order; the wallet client opens its own bus connection per operation;
  each call is bounded at 5 s and each operation at 10 s.

- **A10 (plan check, ruling 1).** Remove and `lantern undo-setup` can race a typed PIN that
  is still being saved. After the undo finishes, the run loop also asks the prompt to forget
  that phone's item through the prompt's one-at-a-time queue (`hub.forget_pin(serial)`),
  unless the undo's own line said `saved PIN: none`. When the undo runs as lanternd stops,
  this is best effort: a save already sent to the wallet can survive, and the next Remove or
  untick deletes it. As built, `lantern undo-setup` refuses whenever lanternd answers, so it
  runs only while lanternd is down, no save can be in flight then, and only the tray's Remove
  gets this extra forget.
- **A11 (plan check, ruling 2).** A15, A16 and A17 below refine this; where they differ they
  win. After an attempt's 60 s limit expires, that phone's next
  `unlock_result` belongs to no attempt: it is logged (reason only) and nothing is saved or
  forgotten because of it, and no notice is shown for it (an `ok` still ends the stretch). A
  `"busy"` result does not use up the marker: the helper answers `"busy"` at once for a PIN
  that arrives while the old attempt still runs, so it comes before the late result. The
  marker is dropped at that phone's next session start (not at `unlocked`, which the helper
  can send before the late result). So a late result can never be credited to a PIN typed
  afterwards.
- **A12 (plan check, ruling 3).** `pin_rejected` is written **before** a saved PIN is handed
  to the session, and cleared again when the attempt ends in an unlock, in a result where
  nothing was typed, or as not sent, only while `remember_pin` is still set. A lanternd that
  crashes or is killed mid-attempt therefore never sends that PIN again. Cost: after such a
  crash a correct PIN is forgotten and Sahaj types it once more. While an attempt is in
  flight, that phone's wallet queue is held, so no owed delete runs against it. Cost: an
  untick or Remove during an attempt waits for the attempt to end (at most 60 s) before the
  item is deleted.
- **A13 (plan check).** Every wallet operation first reads the default collection's `Locked`
  property and does nothing on a locked wallet. zbus errors from wallet calls are never
  logged or formatted (they can quote message bodies). If `ksecretd` reports a closed wallet
  as unlocked and shows its own dialog on a search, Lantern can't prevent that dialog: the
  call times out and the normal notice follows. The acceptance run sheet checks for it.

- **A14 (first build of Task 3).** A typed PIN's save clears `pin_rejected` only while `remember_pin`
  is still set, and stores nothing when the option was switched off while the save waited. So
  an untick or Remove that lands during a save always leaves its delete owed until it is
  confirmed. This narrows A3's "cleared by a typed PIN that is saved".

- **A15 (Task 3's review).** This narrows A11 and A7.
  - A phone's new session ends that phone's attempts from the old session at once: a saved PIN
    still awaiting its result is forgotten as "maybe typed" (an `unlock` frame queued to a
    session that then ended counts as sent), and a typed PIN awaiting its result is not saved.
    Cost: a cable blip in the seconds an automatic unlock takes forgets a correct PIN, and
    Sahaj types it once more. The late-result marker is armed only by a 60 s expiry within one
    session, and a result it swallows also drops a typed PIN that was waiting.
  - One attempt in flight per phone covers typed PINs too: a second dialog waits for the first
    PIN's result, so a result is never credited to a PIN typed after it.
  - Lock events from the hub to the prompt are never dropped (an unbounded queue; they are
    edges and carry no PIN).

- **A16 (Task 3's re-review).** A PIN, saved or typed, carries the number of the session it was
  asked for, and lanternd sends it only into that same session of that phone. A PIN whose
  session has ended is wiped unsent. Cost: a correct saved PIN caught by a cable blip in the
  moment of the wallet lookup is forgotten without having been typed (A15's rule already ended
  its attempt as "maybe typed"), and Sahaj types it once more.

- **A17 (Task 3's second re-review).** A "not sent" answer names the session number of the PIN
  it refused, and only the attempt (or the typed PIN awaiting its result) with that number takes
  it. No cost to Sahaj.

- **A18 (final review).** Every PIN handed on carries its own hand-off number, and a "not sent"
  answer is taken only by the attempt with that number. This replaces A17's matching by session
  number (the hub still sends by session number, A16) and closes the case recorded as B-R3-1.
  No cost to Sahaj.
- **A19 (final review).** A forget Sahaj asked for (untick, Remove) is owed until the wallet
  confirms the delete: `pin_rejected` is set first. Cost: after an untick with KDE Wallet
  closed, the record shows the owed delete until the wallet is next open while the phone
  connects or locks.
- **A20 (final review).** Lantern searches only the default wallet, the one it has just read as
  open, and never starts the secret service itself. Cost: with the service not running, the
  saved PIN is not used and nothing is saved until something else starts it.

## Left to the builder

- Where the wallet client lives (a `secrets` module beside `notices`) and how it shares the
  session bus connection.
- The exact tray row wording and position within the phone's slot.
- Whether the prompt reads the record directly or through the `View`.
- The host fact checks before the plan: `ksecretd` accepts `OpenSession("plain")`,
  `CreateItem` into the default collection without a prompt while the wallet is open, and
  `SearchItems` with these attributes. Run these against a private test collection or a
  throwaway item that is deleted at once, and leave nothing in his wallet.
