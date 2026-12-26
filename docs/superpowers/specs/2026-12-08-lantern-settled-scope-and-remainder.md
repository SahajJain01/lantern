# Lantern: settled scope and remainder — recovery snapshot

Date: 2026-12-08. Status: **RECOVERY SNAPSHOT, not a new design or owner approval.**
Existing specifications, dated amendments and evidence gates remain authoritative.
This document reconciles surviving source with historical reports; it authorizes no execution.

## 1. Scope, evidence and notation

- Planning base: `e379507434b9baf1e8309e65adc838e94f8f4108`, preserved W85 WIP.
- Main baseline: `ad92f6fbdcbdefade4a8b229a3232eedfa492686`.
- Neither the W85 planning base nor an archive marker is an accepted release candidate.
- `20fbcb4` has first parent `e379507`; their tree diff is empty, checked during recovery.
- **Correction:** W85 Tasks 2 and 5 survive at this base; they are not lost.
- The older `2e517cb` W85 recovery handoff is stale on that specific point.
- W61 archive `0c0c0ac` has first parent `9b243b5`; their tree diff is empty.
- W87 `b5242a5` remains a separate partial implementation lane.
- Main also contains a separate, installed, uncommitted display-wake field fix.
- That field fix and main's uncommitted roadmap additions are outside this planning base.
- Recovery read source before history and performed only local read-only Git/file inspection.
- No builds, tests, private-bus experiments, services or device commands ran in this recovery.
- Historical passing results below are **not fresh verification** of any integrated candidate.
- Original default-profile owner history was unavailable: `session_search` denied access.
- No alternate access to that owner's history is used as approval provenance here.
- Dated in-repository decisions are retained, with that provenance limitation explicit.
- The private controller ledger records base selection and rulings; it is not product approval.

Source shorthand used below:

| Key | Repository source |
|---|---|
| CORE | `docs/superpowers/specs/2026-11-07-lantern-design.md` |
| MULTI | `docs/superpowers/specs/2026-11-14-lantern-multi-phone-design.md` |
| NOTIF | `docs/superpowers/specs/2026-11-18-lantern-notifications-design.md` |
| PIN | `docs/superpowers/specs/2026-11-22-lantern-saved-pin-design.md` |
| MCP | `docs/superpowers/specs/2026-11-22-lantern-mcp-design.md` |
| AUDIO | `docs/superpowers/specs/2026-11-27-lantern-window-audio-design.md` |
| ROAD | `docs/superpowers/specs/2026-11-18-lantern-roadmap-draft.md` |
| FIX | `docs/superpowers/plans/2026-11-28-lantern-restart-restore-fixes.md` at `cca3e36`, inherited by this base |
| PAUSE | `docs/superpowers/specs/2026-11-27-lantern-encoder-pause-design.md` at `939ff79` |
| LAT | `docs/superpowers/specs/2026-11-27-lantern-latency-harness-design.md` at `9b243b5` |

Line anchors describe the inspected revisions, not promised line numbers after later edits.
A source on another preserved commit is not assumed present or integrated in this worktree.

## 2. Authority and amendment precedence

- CORE defines the desktop-window product and reversible phone-state requirements.
- MULTI's dated addendum replaces the earlier one-live-phone limitation.
- PIN deliberately reverses the earlier prohibition on storing a PIN, but only via Secret Service.
- PIN amendments A1–A20 override its earlier storage, attempt and deletion prose.
- MCP planning/build amendments 1–27 override its original mechanism descriptions.
- MCP amendment 7 and the 8c plan preserve the locked-PC evidence gate.
- AUDIO reverses the PC-microphone non-goal and replaces whole-phone audio for window apps.
- AUDIO build amendments 1–19 override the original defaults and implementation details.
- LAT's building amendments override ROAD's initial harness sketch and old statistics.
- `9b243b5:ROAD:573–595` records decisions 14a–17a: they are no longer open questions.
- The initial ROAD header and recommended numbered plan list are not a current execution queue.
- Later acceptance records take precedence over older generic “pending” paragraphs.
- Historical permission to build does not imply permission to install, merge, publish or spend now.

## 3. Settled scope, surviving code and remainder

| Area | Settled scope / source | Surviving state and remaining work |
|---|---|---|
| Core windows | Separate app display/window, native resize, close = quit, launcher identity; CORE:19–47 | Built in main baseline; do not rebuild. Real IME, rotation, long multi-window runs and games retain acceptance gaps. |
| Desktop integration | Text clipboard, hidden keyboard, reversible setup; CORE:29–35 and existing desktop-integration plan | Built baseline. Source presence is not proof of every real-desktop/IME path. |
| Several phones | Per-phone choices and simultaneous sessions; MULTI:268–301 | Built baseline; dated addendum supersedes older one-phone rules. |
| PIN prompt | Existing unlock-prompt design and plan | Built baseline. Preserve routing, lock-state and no-secret-log safeguards. |
| Saved PIN | Secret Service only; one attempt lifecycle, fail-safe forgetting; PIN:16–19,175–275 | Built baseline. Do not redesign storage; preserve amendments and distinguish optional wallet/reboot checks. |
| Notifications | Dedicated listener/click design; NOTIF:18–73,206–272 | Built baseline. Per-app mute is later settings work; do not duplicate the existing bridge. |
| MCP A | Local stdio tools, ordinary windows, user input wins; MCP:16–55,271–336 | Historically accepted except locked-PC R7. Current integrated behavior still needs its named evidence. |
| MCP B | Unlock, clipboard, notification tools; MCP:584–698 | Built baseline; dated 28 Nov acceptance passed, with individually deferred observations. |
| MCP C | Agents continue while PC locked; existing 8c plan:13–28 | Evidence-gated, not an unconditional next build. R7 controls whether any held-window mechanism is needed. |
| Window audio | Automatic per-window sound and PC microphone over Lantern's link; AUDIO:22–47 | Built; historical acceptance passed on one Android version. No audio for agent-opened windows. |
| Audio defaults | Echo cancellation stays on despite failed measurement; AUDIO:435–441 | Owner override is settled. Retired Bluetooth routing is not an implementation lane to revive. |
| Restart/restore | Four verified defects; FIX:20–55,79–180 | Partially implemented in fullest W85 base. Complete and independently review the surviving work. |
| Display wake | Separate main field fix; main working-copy HANDOFF:8–27 | Installed and minimize/restore input user-confirmed historically; not in committed planning base. Close-release/multi-window proof remains. |
| Encoder pause | App keeps running; stop video when compositor stops drawing; PAUSE:21–61 | Partial W87 WIP, not accepted. S11 and fresh-picture behavior remain evidence gates. |
| Latency | Relative side-by-side comparison; speed-first on confirmed FAIL; LAT:20–56 | Built/reviewed historically on W61; device unaccepted. Recover and integrate existing work, not a new harness. |
| Non-window audio | Background/notification sound remains outside window audio; AUDIO:31–34,344–349 | Requested remainder. Ownership/timing choices and capture interaction are not settled implementation details. |
| Gamepads | Real external controllers follow active Lantern game window; ROAD:276–346 | Accepted goal, proposed detailed behavior. Live display reassociation remains unverified. |
| File drop | Deliver through Android share, Downloads fallback; ROAD:134–197 | Accepted goal, not a finished design. Constraints and blocked cross-profile behavior remain decisions. |
| Settings window | Consolidate phones/options; ROAD:440–476 | Requested remainder. Include per-app notification mute and proposed per-app audio controls; toolkit/tray migration undecided. |
| Connected camera as PC webcam | Separate main working-copy ROAD:16–20 | Requested idea, not an approved design. Source, compatibility and privacy still need scope. |
| KDE Send to phone | Separate main working-copy ROAD:22–26 | Explicit future request, not an approved transfer design. Destination/device/security semantics remain open. |
| Later compatibility work | README:989–996 | Preserve Wi-Fi/Tailscale transport, optional aspect override, full-edge encoding and broader hardware/desktop support as later ideas. |
| Field follow-ups | HANDOFF “Next” and “Known minor issues”; README:979–1012 | Keep shortcut behavior, keyboard drift, rare encoder resize failure and deferred minors visible; do not silently promote all to W85 scope. |

## 4. W85 current-code recovery, not a fresh implementation verdict

The reusable plan is FIX, six tasks; its specification is inside the plan, not a new design.
The archive correction matters: completion must start from recovered code, not recreate it.

| Task | Source at the planning base | Recovery classification / next gate |
|---|---|---|
| 1: test environment and pair refusal | `74a5bb0`; suite self-tests and same-phone guard | Committed implementation survives; repeat independent review and isolated verification later. |
| 2: owed permission reporting | `e379507` changes `tools/device_test.py`, `tools/acc.py` and tests | Recovered WIP present. Review behavior and finish; previous “lost” report does not apply. |
| 3: adb server lifetime | `9b18bb4`; `host/lantern/src/adb_server.rs` and tests | Implementation survives; prior review evidence is historical. Scope timeout/fallback behavior needs renewed review. |
| 4: S12 spike script | `309b62b`; spike script and README entry | Offline artifact survives; safety review incomplete, no S12 device result. |
| 5: keyboard end check | `e379507`; `Journal.java`, `SettingsBackend.java` and helper tests | Recovered WIP present, explicitly untested/unreviewed commit. Do not claim finished. |
| 6: acceptance/docs | Existing FIX task, no completed acceptance bundle established | Complete/rebaseline after code review and interface reconciliation. |

Current inspected anchors supporting Tasks 2/5:

- `android/helper/src/dev/lantern/helper/Journal.java:27–28` has provisional `SETTLE_MS = 500`.
- `Journal.java:108–113,171–218` implements the restore-end keyboard check and bounded fallback.
- `SettingsBackend.java` and recovered helper tests changed in `e379507` alongside that logic.
- `tools/acc.py:2141–2192` counts owed revocations and makes the end check fail while owed.
- `e379507` also changes suite reporting and its self-tests; inspect their exact exit semantics.
- `host/lantern/src/adb_server.rs:81–209` contains managed-server detection, scope start and fallback.
- These are source-presence claims only; they do not establish green tests or acceptable behavior.

FIX:168–180 is binding: host-only Task 5 work may use 500 provisionally.
S12 rows A–C settle the value/evidence; row D reopens the restore approach.
No merge before S12 runs and its outcome is applied; an unrun spike is not a passing row.
Historical P91/P92 choices are recorded in `2e517cb:docs/handoffs/2026-12-01-W85.md:27–29`.
They are provenance, not permission for device action in this session.

## 5. Dependency and iteration outline

This is a recovery order, not a newly approved product schedule or implementation plan.

1. **W85 first:** reuse FIX; rebaseline against `e379507`, review all surviving task code.
   Complete only missing or defective pieces, retaining Tasks 2/5 instead of recreating them.
   Renew independent specification/code-quality review, then isolated gates in later execution.
2. **Display-wake integration before any candidate install:** reconcile the separate main fix.
   Review its lifetime and interaction with restore/pause; preserve its current installed behavior.
   An install must include that fix or have explicit owner approval for its absence.
   A pristine W85-base binary would otherwise silently remove a field-tested behavior.
3. **W61 recovery can be parallel only after file ownership is checked.**
   Archive `0c0c0ac` preserves `9b243b5`; recover LAT, its plan and existing implementation.
   Check companion test-screen/link files, tools, protocol documentation and HANDOFF overlap.
   Use separate ownership for review/rebaseline; serialize integration of conflicting edits.
   Do not start a second latency implementation or treat historic reviews as integration proof.
4. **Latency acceptance remains an ordering gate for feature expansion.**
   LAT:37–42 defines PASS/FAIL/INCONCLUSIVE from the mean and confidence interval.
   A confirmed FAIL invokes the accepted speed-first/direct-stream follow-up before other features.
   INCONCLUSIVE requires more evidence, not a verdict or speculative stream rewrite.
5. **W87 pause follows W85:** preserve `939ff79` and partial W87 code.
   Resolve/review the nested private-bus signal-cleanup defect before any real nested run.
   S11 controls suspend behavior; preserve the pre-spike `SUSPEND_EXPECTED = False` fallback.
   Recheck overlap and numbering after W85/W61 integration; do not trust old reserved numbers.
   See `b5242a5:docs/handoffs/2026-12-01-w87.md:8–31`.
6. **R7 then 8c, never the reverse:** the existing 8c plan:19–23 supplies three outcomes.
   Unrun/inconclusive R7 means no speculative held-window implementation.
   Complete pass means documentation-only closure; reproduced failure scopes the required mechanism.
7. **Later feature iterations:** non-window audio, gamepads, drop and settings retain roadmap scope.
   Reuse accepted goals; resolve their own material choices when their design iteration begins.
   Preserve webcam and Send-to-phone as separate future requests, not implicit W85 additions.

W85 correctness/restore work is not blocked by later product choices in section 7.
The speed-first rule concerns measured feature expansion; do not invent a latency result now.
No independent lane may mutate the same files or shared acceptance resources without ownership.

## 6. Invariants, non-goals and checks that catch a breach

| Rule / boundary | Existing associated check or acceptance gate |
|---|---|
| Phone settings journaled before changes; restore only while still Lantern-owned | CORE anti-goals; journal/session/Cleanup tests; S12 and FIX restore run sheet |
| Restore cannot silently finish on Lantern keyboard | Recovered `JournalTest`, `CleanupTest`, `SessionTest`; S12 outcome table and desk keyboard read-back |
| Daemon restart must not kill a managed adb server | `adb_server_tests.rs`, CLI fakes; FIX server-lifetime desk acceptance |
| Owed permission revoke is not reported as clean | Recovered `test_acc.py`/`test_device_test.py`; FIX end-check and explicit restore-permissions sheet step |
| Protocol remains v1 and existing bytes unchanged | Protocol specification and golden-vector tests; FIX makes no protocol change |
| An optional subsystem cannot fail the whole session | Existing companion/audio fallback tests and unavailable-state acceptance |
| No private text, audio samples or secrets in logs | Redacting protocol types, secret-path tests and fixed-word/count-only acceptance tooling |
| PIN never reaches agents; no retry credited to another attempt/session | PIN A15–A20 and unlock state-machine tests; existing saved-PIN acceptance |
| Agent action targets its named window/phone; owner's input wins | MCP agent/input tests, focus hand-back and interruption device checks |
| Pausing never sleeps the app or pauses sound/microphone | PAUSE:29–61; S11 lifecycle observations and pause/audio acceptance |
| Paused screenshot and restored view must be current | PAUSE named fresh-screenshot/keyframe tests and S11 still-app resume case |
| No unsafe nested private-bus service activation or leaked cleanup | W87 Task 1 signal/stop tests and independent review before real nested acceptance |
| Latency result must compare genuinely matched streams | LAT building amendments; `tools/test_latency.py`; real-platform acceptance, not fakes alone |
| Desktop captures do not survive decode or enter logs | LAT:80–99 screenshot cleanup tests across failure/signal paths |
| No unintended microphone or sound for agent-opened windows | AUDIO device item 58 and host/helper isolation tests |
| No root, phone desktop recreation or new network MCP | CORE:49–74; MCP:30–55; review scope and existing local-transport tests |

Additional non-goals remain: no general hardware-support promise, image clipboard or notification replies.
No touch-to-controller mapping or multiple windows of the same app is added by this snapshot.
PC-camera-to-Android remains outside the accepted microphone reversal (CORE:59–62).
Connected-camera-to-PC webcam is a different requested feature and is not rejected by that rule.
W85 excludes changing the service unit, a pseudo-keyboard classification rule and fixing keyboard drift's cause.
FIX:52–55 and its S12 evidence gate control those exclusions.

## 7. Later decisions and provenance gaps

These are not questions to answer now and do not block W85's offline completion.

| Later topic | Source-backed alternatives / inherited recommendation, not acceptance |
|---|---|
| Background audio ownership/timing | ROAD questions 5/7: both phones vs focused/first; connected vs window-dependent/off-default. Initial recommendation: both, connected with a switch. |
| Background phone speaker | ROAD question 6 and AUDIO's narrower reversal: window apps are settled silent; recheck the remaining background capture choice rather than assuming whole-phone behavior. |
| Gamepad lifetime/routing/rumble | ROAD questions 8–11: daemon lifetime vs phone/window; focused phone vs first; last window vs nowhere; rumble later vs now. Recommendations remain proposed. |
| Drops and blocked work-profile sharing | ROAD questions 12–13: files-only 2 GiB proposal vs folders/no cap; personal Downloads fallback vs refusal. No accepted choice recovered. |
| Settings toolkit/tray | ROAD questions 18–19: egui vs native toolkit/checklist; move option rows vs retain them. Dependency feasibility is not owner approval. |
| Webcam / Send to phone | Main's uncommitted ROAD:16–26 records requests only. Exact device/source, destinations, compatibility and privacy behavior need a dedicated design. |
| MCP global keys | MCP:317–324 retains a conservative refusal pending an owner answer. Do not infer a new approval from the broader tooling goal. |

Owner history unavailable means unanswered provenance must remain explicit, not guessed.
Decisions 14–17 are nevertheless documented as settled in `9b243b5:ROAD:573–595` and LAT/PAUSE.
Echo default/Bluetooth retirement are documented owner amendments in AUDIO:435–441.
A later owner answer may supersede these snapshots; reconcile the exact answer before changing scope.

## 8. Historical evidence versus verification still owed

- W61: `9b243b5:docs/HANDOFF.md:38–59` records task reviews, final fixes and historical gates.
- W61 device acceptance was still pending; there is no recovered latency verdict to act on.
- Main's dated audio acceptance passed; Android-version coverage and long-call behavior remain limited.
- Display wake: historical installed-build confirmation is not proof of close-release or multiple windows.
- W85: `e379507` explicitly labels recovered changes unfinished, untested and unreviewed.
- W87: `b5242a5` records incomplete/unreviewed wire and cleanup work; S11 did not run.
- R7 and S12 remain unrun in this recovery; no phone behavior is newly verified here.
- Current verified facts are source presence, commit/tree relationships and preserved separation of lanes.
- Fresh integrated tests, review, desk readiness and scoped install/release approval are still owed.
- Original owner-session approval messages were not retrievable; repository records are cited as records.

This snapshot changes no authoritative specification and grants no commit, merge, push or install permission.
