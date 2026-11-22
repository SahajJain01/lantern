# Lantern — saved phone PIN, automatic unlock (design)

Date: 2026-11-22 · Status: draft for Sahaj's approval · Builds on Plan 4a (unlock prompt),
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

## Left to the builder

- Where the wallet client lives (a `secrets` module beside `notices`) and how it shares the
  session bus connection.
- The exact tray row wording and position within the phone's slot.
- Whether the prompt reads the record directly or through the `View`.
- The host fact checks before the plan: `ksecretd` accepts `OpenSession("plain")`,
  `CreateItem` into the default collection without a prompt while the wallet is open, and
  `SearchItems` with these attributes. Run these against a private test collection or a
  throwaway item that is deleted at once, and leave nothing in his wallet.
