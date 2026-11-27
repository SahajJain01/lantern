//! Unlocking a PIN-locked phone from the PC: one "Unlock your <phone>" notification per phone
//! per locked stretch, a KDE password dialog behind its action (one dialog at a time across
//! phones), and the PIN handed to the run loop with its phone's serial, which sends it to that
//! phone's helper as one `unlock{pin}` frame. After the unlock, apps whose open the lock blocked
//! are opened again.
//!
//! The PIN never reaches a log line, an error string, `Debug` output or a process argument: it
//! lives in a [`Pin`] (overwritten when dropped) from the dialog's stdout to the frame.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use futures_util::StreamExt;
use lantern_proto::{unlock_detail, LockReason, SecretPin, UnlockOutcome};
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex, OwnedMutexGuard};
use tokio::task::{JoinError, JoinHandle, JoinSet};
use tokio::time::{sleep_until, Instant};
use zbus::Connection;

use crate::daemon::companion;
use crate::daemon::control::View;
use crate::notices::{escape_markup, Notices, Signal};
use crate::secrets::{pin_allowed, Found, Wallet, WalletError};

/// What [`Pin::parse`] says about anything but 4 to 16 ASCII digits.
pub const PIN_FORMAT: &str = "the PIN must be 4 to 16 digits";

/// A phone PIN (4-16 ASCII digits) on its way to one `unlock` frame. `Debug` prints
/// `Pin(<redacted>)`, there is no `Display`, and dropping it overwrites its buffer.
pub struct Pin(ManuallyDrop<Vec<u8>>);

impl Pin {
    /// Accepts 4 to 16 ASCII digits after trimming one trailing newline (kdialog and echo end
    /// their output with one). Anything else is refused with [`PIN_FORMAT`], and `raw` is wiped
    /// either way.
    pub fn parse(raw: String) -> Result<Pin, &'static str> {
        // Wrapped first, so every return path wipes `raw`.
        let mut pin = Pin(ManuallyDrop::new(raw.into_bytes()));
        if pin.0.last() == Some(&b'\n') {
            // The byte stays in the buffer's capacity, which Drop wipes too.
            pin.0.pop();
        }
        if (4..=16).contains(&pin.0.len()) && pin.0.iter().all(u8::is_ascii_digit) {
            Ok(pin)
        } else {
            Err(PIN_FORMAT)
        }
    }

    /// A value borrowed from a Secret Service reply: copied into a buffer of exactly its size,
    /// wrapped in the `Pin` before the copy (so nothing of ours is left unwiped, and the buffer
    /// never grows). Exactly 4 to 16 ASCII digits, else [`PIN_FORMAT`].
    pub(crate) fn from_secret(value: &[u8]) -> Result<Pin, &'static str> {
        let mut pin = Pin(ManuallyDrop::new(Vec::with_capacity(value.len())));
        pin.0.extend_from_slice(value);
        if (4..=16).contains(&pin.0.len()) && pin.0.iter().all(u8::is_ascii_digit) {
            Ok(pin)
        } else {
            Err(PIN_FORMAT)
        }
    }

    /// The same digits in a buffer of its own, wiped when that copy drops.
    pub(crate) fn duplicate(&self) -> Pin {
        let mut copy = Vec::with_capacity(self.0.len());
        copy.extend_from_slice(&self.0);
        Pin(ManuallyDrop::new(copy))
    }

    /// The digits. Never log them.
    pub(crate) fn digits(&self) -> &str {
        // Only ASCII digits pass `parse`.
        std::str::from_utf8(&self.0).unwrap_or_default()
    }

    /// The wire form for the one `unlock` frame.
    pub(crate) fn secret(&self) -> SecretPin {
        SecretPin::new(self.digits().to_owned())
    }

    /// Overwrites the whole buffer, spare capacity included.
    fn wipe(&mut self) {
        let ptr = self.0.as_mut_ptr();
        for i in 0..self.0.capacity() {
            // SAFETY: `i` is within the buffer's allocation.
            unsafe { std::ptr::write_volatile(ptr.add(i), 0) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }

    /// The buffer's address and capacity, so a test can read it after the drop.
    #[cfg(test)]
    fn buffer(&self) -> (*const u8, usize) {
        (self.0.as_ptr(), self.0.capacity())
    }
}

#[cfg(test)]
thread_local! {
    /// Set by a test: a dropped Pin's (wiped) buffer is leaked so the test can read it.
    static LEAK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A test's view of a PIN's buffer after the PIN drops (see [`Pin::watch`]).
#[cfg(test)]
pub(crate) struct Watched {
    ptr: *const u8,
    cap: usize,
}

#[cfg(test)]
impl Pin {
    /// Keeps this PIN's buffer readable after its drop (on this thread), so a test elsewhere
    /// in the crate can check it was wiped.
    pub(crate) fn watch(&self) -> Watched {
        LEAK.with(|leak| leak.set(true));
        let (ptr, cap) = self.buffer();
        Watched { ptr, cap }
    }
}

#[cfg(test)]
impl Watched {
    /// Whether the watched PIN's whole buffer reads zero. Call only after that PIN dropped.
    pub(crate) fn wiped(self) -> bool {
        // SAFETY: LEAK kept the allocation alive; every byte of it was written.
        let bytes: Vec<u8> = (0..self.cap)
            .map(|i| unsafe { std::ptr::read_volatile(self.ptr.add(i)) })
            .collect();
        LEAK.with(|leak| leak.set(false));
        // SAFETY: the leaked buffer, freed once here.
        drop(unsafe { Vec::from_raw_parts(self.ptr as *mut u8, 0, self.cap) });
        bytes.iter().all(|b| *b == 0)
    }
}

impl Drop for Pin {
    fn drop(&mut self) {
        self.wipe();
        #[cfg(test)]
        if LEAK.with(std::cell::Cell::get) {
            return;
        }
        // SAFETY: dropped exactly once, here.
        unsafe { ManuallyDrop::drop(&mut self.0) };
    }
}

impl std::fmt::Debug for Pin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pin(<redacted>)")
    }
}

impl PartialEq for Pin {
    fn eq(&self, other: &Self) -> bool {
        *self.0 == *other.0
    }
}

impl Eq for Pin {}

/// What the daemon's [`crate::daemon::ipc::Hub`] tells [`run`] about a phone's lock. Each
/// event names the phone (`serial`) whose helper sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockEvent {
    /// The helper's `locked{reason}`: the lock blocked a copy, a paste or an open (or was there
    /// when the session came up).
    Locked { serial: String, reason: LockReason },
    /// The helper's `unlocked`, or the session ended: the locked stretch is over.
    Unlocked { serial: String },
    /// The helper's `unlock_result`.
    Result {
        serial: String,
        ok: bool,
        reason: Option<String>,
    },
    /// Sent right after the stretch ended in an unlock: the apps (pkg, user) on phone `serial`
    /// whose open the lock blocked in the last 2 minutes, each once.
    Reopen {
        serial: String,
        apps: Vec<(String, u32)>,
    },
    /// Forget phone `serial`'s saved PIN: the option was switched off, or the phone was
    /// removed (Decision 14).
    Forget { serial: String },
    /// The hub did not send a PIN it was handed for phone `serial` (no live link, its stretch
    /// is over, its helper queue closed or wedged): nothing reached the phone.
    /// `session` is the stamp of the PIN it refused ([`PinFor::session`]): only the attempt or
    /// typed PIN of that phone with that stamp is affected (design A17).
    /// `handoff` is the prompt's number for that hand-off ([`PinFor::handoff`]), echoed
    /// unchanged.
    NotSent {
        serial: String,
        session: u64,
        handoff: u64,
    },
    /// Phone `serial`'s session came up (a new session: no result crosses it). `session` is the
    /// hub's number for it: every PIN asked in one of its stretches carries it (design A16).
    Connected { serial: String, session: u64 },
    /// An agent's `unlock_phone` read phone `serial` locked: how does its stretch stand? `ask`
    /// is the hub's request id, echoed in the [`AgentUnlock`]. The prompt never starts a
    /// lookup, hands on a PIN or opens a dialog for it.
    AgentAsk { serial: String, ask: u64 },
}

/// The prompt's answer to one [`LockEvent::AgentAsk`]: the stretch ended in an unlock
/// (`Unlocked`), or it is still locked and waiting for him (`Waiting`, with how its attempt
/// ended). `detail` is always one of [`unlock_detail`]'s fixed values: never a helper reason,
/// a PIN, a dialog text or a wallet value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentUnlock {
    pub ask: u64,
    pub outcome: UnlockOutcome,
    pub detail: Option<&'static str>,
}

/// A PIN on its way to the run loop, pinned to the phone it is for. `saved`: it came from the
/// wallet (the automatic attempt), not from the dialog. `Debug` shows no digits.
#[derive(Debug)]
pub struct PinFor {
    pub serial: String,
    pub pin: Pin,
    pub saved: bool,
    /// The hub's number of the session whose stretch it was asked in: the hub sends it only
    /// while that phone's live session has this number (design A16).
    pub session: u64,
    /// The prompt's own number for this hand-off (from 1, never reused in a run): the hub
    /// echoes it in [`LockEvent::NotSent`], and the prompt applies a "not sent" only to the
    /// attempt with this number (design A18).
    pub handoff: u64,
}

/// A cheap, cloneable handle that asks the unlock prompt for its PIN dialog for one phone: the
/// tray's Unlock row. It takes the notification action's path (one dialog at a time, the
/// answer pinned to the phone), and opens nothing unless the phone it names has its locked
/// stretch open; the holder never runs the dialog and never sees the PIN.
#[derive(Debug, Clone)]
pub struct Request(mpsc::Sender<String>);

/// The prompt's end of [`Request`]s, for [`run`].
#[derive(Debug)]
pub struct Requests(mpsc::Receiver<String>);

impl Request {
    /// A handle and the receiving end [`run`] takes.
    pub fn channel() -> (Request, Requests) {
        // A few pending asks (one per phone clicked before the prompt looks); more are dropped.
        let (tx, rx) = mpsc::channel(4);
        (Request(tx), Requests(rx))
    }

    /// Asks for the PIN dialog for phone `serial` without waiting. A click while the channel is
    /// full is dropped.
    pub fn ask(&self, serial: String) {
        match self.0.try_send(serial) {
            Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => {}
            Err(mpsc::error::TrySendError::Closed(_)) => {
                tracing::warn!("unlock: the prompt is gone; no PIN dialog")
            }
        }
    }
}

/// The PIN dialog: a command whose stdout (exit 0) is the PIN. `{name}` in an argument becomes
/// the phone's name, escaped for markup (the dialog's text is rich text).
#[derive(Debug, Clone)]
pub struct Prompt {
    pub program: PathBuf,
    pub args: Vec<String>,
}

impl Prompt {
    /// `kdialog --title Lantern --password "<qt>Enter the PIN for {name}{remember}</qt>"`: rich
    /// text, so Qt shows the (escaped) name as typed whatever it holds. `{remember}` is
    /// `. Lantern will remember it.` while the phone's option is on, else empty.
    pub fn kdialog() -> Self {
        Self {
            program: "kdialog".into(),
            args: [
                "--title",
                "Lantern",
                "--password",
                "<qt>Enter the PIN for {name}{remember}</qt>",
            ]
            .map(str::to_owned)
            .into(),
        }
    }
}

/// The notification action that opens the PIN dialog.
const ACTION: &str = "unlock";

/// "Unlock your {name}" and its body. Summaries are plain text in Plasma, so `name` is
/// escaped for markup in the body only.
pub fn locked_notice(name: &str) -> (String, String) {
    (
        format!("Unlock your {name}"),
        format!(
            "Lantern can't paste or open apps while {} is locked.",
            escape_markup(name)
        ),
    )
}

/// The notification for a failed unlock (`unlock_result{ok:false, reason}`); `name` and
/// `reason` are escaped in the body only, as [`locked_notice`].
pub fn failed_notice(name: &str, reason: Option<&str>) -> (String, String) {
    match reason {
        Some("wrong PIN") => (
            format!("That PIN didn't unlock {name}"),
            "wrong PIN".to_owned(),
        ),
        // Unconfirmed is not the user's error: never invite another guess toward a lockout.
        Some("unlock not confirmed") => (
            format!("Couldn't unlock {name}"),
            format!(
                "Lantern couldn't confirm {} unlocked. Check the phone before trying again.",
                escape_markup(name)
            ),
        ),
        other => (
            format!("Couldn't unlock {name}"),
            escape_markup(other.unwrap_or("unlock failed")),
        ),
    }
}

/// The `lantern open` arguments that reopen `pkg` for `user` on `phone` (`--` before the
/// package, so it is never read as an option).
pub fn reopen_args(pkg: &str, user: u32, phone: Option<&str>) -> Vec<String> {
    let mut args = vec!["open".to_owned()];
    if let Some(phone) = phone {
        args.extend(["--phone".to_owned(), phone.to_owned()]);
    }
    if user != 0 {
        args.extend(["--user".to_owned(), user.to_string()]);
    }
    args.extend(["--".to_owned(), pkg.to_owned()]);
    args
}

/// Phone `serial`'s name for notification texts.
fn phone_name(view: &watch::Receiver<View>, serial: &str) -> String {
    view.borrow()
        .phone(serial)
        .map(|p| p.display_name().to_owned())
        .unwrap_or_else(|| "phone".to_owned())
}

/// Shows phone `serial`'s notice (replacing the one it shows) with the `unlock` action
/// labelled `label`. If another notification server answered than the one `generation`
/// names (it restarted), every other phone's notice id belongs to the server that is gone:
/// forgotten, not closed.
async fn show(
    notices: &mut Notices,
    generation: &mut u64,
    locks: &mut HashMap<String, PhoneLock>,
    serial: &str,
    (summary, body): (String, String),
    label: &str,
) {
    let replaces = locks.get(serial).map_or(0, |lock| lock.shown);
    let id = notices
        .notify(replaces, &summary, &body, &[(ACTION, label)])
        .await;
    if notices.server_generation() != *generation {
        *generation = notices.server_generation();
        tracing::debug!("the notification server restarted: unlock notices forgotten");
        for lock in locks.values_mut() {
            lock.shown = 0;
        }
    }
    locks.entry(serial.to_owned()).or_default().shown = id;
}

/// The dialog's stdout buffer: a PIN and its newline fit many times over; anything longer is
/// read into the same buffer and discarded, so the buffer never reallocates (an unwiped copy
/// would be left behind).
const DIALOG_BUFFER: usize = 64;

#[cfg(test)]
thread_local! {
    /// Set by [`ask`]: its stdout buffer's capacity when the reading ended (test hook).
    static ASK_CAPACITY: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Runs the PIN dialog: its stdout parsed as a [`Pin`], `Ok(None)` if the user cancelled.
/// `{remember}` in an argument becomes `remember` (Decision 5).
///
/// The dialog is a `kill_on_drop` child read asynchronously: when lanternd stops, [`run`]
/// aborts this future and the dialog is killed, so an unanswered dialog never holds the
/// shutdown (R10). Its stdout is read in chunks into a fixed [`DIALOG_BUFFER`]-byte buffer that
/// is wiped whichever way this ends; more than that is refused with [`PIN_FORMAT`].
async fn ask(prompt: Prompt, name: String, remember: &str) -> Result<Option<Pin>, String> {
    let name = escape_markup(&name);
    let args: Vec<OsString> = prompt
        .args
        .iter()
        .map(|arg| {
            arg.replace("{name}", &name)
                .replace("{remember}", remember)
                .into()
        })
        .collect();
    let program = prompt.program.clone();
    // Building it may block on systemctl (`desktop::command`): off the async workers.
    let command = tokio::task::spawn_blocking(move || crate::desktop::command(&program, &args))
        .await
        .map_err(|error| format!("could not run {}: {error}", prompt.program.display()))?;
    let mut command = tokio::process::Command::from(command);
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not run {}: {error}", prompt.program.display()))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "the PIN dialog has no output".to_owned())?;
    // Wiped when dropped, on every path (an abort included). Its length is fixed: reads go
    // into slices of it, so it never reallocates.
    let mut out = Pin(ManuallyDrop::new(vec![0u8; DIALOG_BUFFER]));
    let mut len = 0;
    let mut over = false;
    let read = loop {
        // Once full, the rest is read over the same buffer and discarded.
        let into = if len < DIALOG_BUFFER {
            &mut out.0[len..]
        } else {
            &mut out.0[..]
        };
        match tokio::io::AsyncReadExt::read(&mut stdout, into).await {
            Ok(0) => break Ok(()),
            Ok(n) if len < DIALOG_BUFFER => len += n,
            Ok(_) => over = true,
            Err(error) => break Err(error),
        }
    };
    #[cfg(test)]
    ASK_CAPACITY.with(|c| c.set(out.0.capacity()));
    let status = child
        .wait()
        .await
        .map_err(|error| format!("PIN dialog: {error}"))?;
    if let Err(error) = read {
        return Err(format!("PIN dialog: {error}"));
    }
    if !status.success() {
        // Cancelled: whatever it printed is wiped (`out` drops here).
        tracing::info!(%status, "PIN dialog cancelled");
        return Ok(None);
    }
    if over {
        return Err(PIN_FORMAT.to_owned());
    }
    // The capacity stays; the bytes past `len` are zeros, wiped again on drop.
    out.0.truncate(len);
    let stdout = std::mem::take(&mut *out.0);
    let raw = match String::from_utf8(stdout) {
        Ok(raw) => raw,
        Err(error) => {
            drop(Pin(ManuallyDrop::new(error.into_bytes())));
            return Err(PIN_FORMAT.to_owned());
        }
    };
    Pin::parse(raw).map(Some).map_err(str::to_owned)
}

/// The longest a PIN handed to the session may wait for its `unlock_result` (Decision 2): a
/// saved PIN with no result by then counts as maybe typed, and a later result belongs to no
/// attempt (Decision 15).
pub const ATTEMPT_LIMIT: Duration = Duration::from_secs(60);

/// How long a PIN waits for the run loop's one slot before the full-queue path (rule (n)).
pub const HANDOFF_WAIT: Duration = Duration::from_secs(2);

/// The saved-PIN side of the prompt: the wallet, the device records, the attempt limit.
#[derive(Debug, Clone)]
pub struct Saved {
    pub wallet: Wallet,
    pub state_dir: PathBuf,
    pub attempt_limit: Duration,
}

/// What an automatic attempt's `unlock_result` means for the saved PIN (Decision 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoOutcome {
    /// The phone is unlocked: the PIN is kept.
    Unlocked,
    /// The phone refused it: forgotten.
    Wrong,
    /// Digits may have reached the keyguard without a confirmed unlock: forgotten.
    MaybeTyped,
    /// Nothing was typed: kept.
    Untyped,
}

/// The outcome of an automatic attempt's result. Only the three reasons the helper gives
/// before typing anything count as untyped; any other failure may have typed.
pub fn auto_outcome(ok: bool, reason: Option<&str>) -> AutoOutcome {
    match (ok, reason) {
        (true, _) => AutoOutcome::Unlocked,
        (false, Some("wrong PIN")) => AutoOutcome::Wrong,
        (false, Some("lock screen not reached" | "lock state unknown" | "busy")) => {
            AutoOutcome::Untyped
        }
        (false, _) => AutoOutcome::MaybeTyped,
    }
}

/// The notice after the phone refused the saved PIN; `name` is raw in the summary (plain text
/// in Plasma) and not in the body.
pub fn saved_failed_notice(name: &str) -> (String, String) {
    (
        format!("The saved PIN didn't unlock {name}"),
        "Lantern forgot it.".to_owned(),
    )
}

/// Whether a typed PIN is saved after its result: only a clean `ok` (not `"already
/// unlocked"`, which proves nothing about the PIN).
pub fn save_after(ok: bool, reason: Option<&str>) -> bool {
    ok && reason.is_none()
}

/// The automatic attempt of one phone.
#[derive(Debug, Default)]
enum Auto {
    #[default]
    Idle,
    /// The wallet lookup runs, for the stretch with this `ended` count.
    Looking { stretch: u64 },
    /// The saved PIN was handed to the session. `held` is the serial's wallet mutex, taken by
    /// the lookup and kept until the attempt ends (Decision 16), so no owed delete runs
    /// against this phone's own pre-written `pin_rejected`.
    Sent {
        since: Instant,
        held: OwnedMutexGuard<()>,
        /// Its hand-off number: only a "not sent" with this number ends it (design A18).
        handoff: u64,
        /// The stretch (`ended` count) it was made for: its result answers only that
        /// stretch's agents' asks.
        stretch: u64,
    },
}

impl Auto {
    fn busy(&self) -> bool {
        !matches!(self, Auto::Idle)
    }
}

/// The detail of a stretch with no attempt of its own to wait for: its saved PIN was handed
/// on (`saved PIN already tried`), could not be tried because an earlier stretch's attempt
/// was still in flight (`busy`), or there was none to try (`no saved PIN`).
fn stretch_detail(lock: &PhoneLock) -> &'static str {
    if lock.auto_used {
        unlock_detail::SAVED_PIN_TRIED
    } else if lock.skipped {
        "busy"
    } else {
        unlock_detail::NO_SAVED_PIN
    }
}

/// A dialog's PIN handed to the session, awaiting its result.
#[derive(Debug)]
struct Typed {
    /// A copy to save after a clean `ok` (the option was on when it was handed on).
    keep: Option<Pin>,
    since: Instant,
    /// Its hand-off number: only a "not sent" with this number drops it (design A18).
    handoff: u64,
    /// The stretch (`ended` count) it was typed in.
    stretch: u64,
}

/// What a wallet lookup found. Every variant but `Found` releases the serial's mutex when the
/// lookup ends.
enum Lookup {
    /// The record doesn't want a saved PIN (no record, or the option off).
    NotWanted,
    /// The record says `pin_rejected`: the item was owed a delete (tried).
    Rejected,
    Found(Pin, OwnedMutexGuard<()>),
    Absent,
    Ambiguous(usize),
    Unavailable(WalletError),
}

/// A lookup task's result: its serial, the stretch it was started for and what it found.
type LookupDone = (String, u64, Lookup);

/// One phone's lock as the prompt sees it.
#[derive(Debug, Default)]
struct PhoneLock {
    /// Its locked stretch is open: from its first `Locked` until `Unlocked` or a successful
    /// `unlock_result`.
    stretch: bool,
    /// Its stretches ended so far: a dialog answer is only good for the stretch it was asked in.
    ended: u64,
    /// Its notification on screen (0: none).
    shown: u32,
    auto: Auto,
    typed: Option<Typed>,
    /// A dialog click came during an attempt in flight (saved or typed): it opens when that
    /// attempt ends.
    dialog_waiting: bool,
    /// An attempt of this phone expired with no `Connected` since its hand-off: its next
    /// non-`"busy"` result belongs to no attempt (Decision 15, design A15).
    orphan: bool,
    /// The hub's number of its latest session (`Connected`; 0 before any).
    session: u64,
    /// The session its open (or last) stretch began in: the number its PINs carry.
    stretch_session: u64,
    /// Agents' asks waiting for the attempt in flight: (hub request id, the stretch it was
    /// asked in), in arrival order.
    asks: Vec<(u64, u64)>,
    /// A saved PIN was handed on in this stretch (its one automatic attempt is used).
    auto_used: bool,
    /// This stretch made no automatic attempt only because an earlier stretch's attempt was
    /// still in flight at its start (its saved PIN could not be tried).
    skipped: bool,
}

/// Phones whose saved PIN failed (or may have been typed) in this run: never used again
/// until a typed PIN is saved. Each phone's rejections are counted, so a save spawned before
/// a newer rejection doesn't lift it (design A15, (g)).
#[derive(Debug, Default)]
struct Rejections {
    now: HashSet<String>,
    count: HashMap<String, u64>,
}

impl Rejections {
    fn insert(&mut self, serial: &str) {
        self.now.insert(serial.to_owned());
        *self.count.entry(serial.to_owned()).or_default() += 1;
    }

    fn contains(&self, serial: &str) -> bool {
        self.now.contains(serial)
    }

    /// The phone's rejections so far: taken when a save is spawned.
    fn mark(&self, serial: &str) -> u64 {
        self.count.get(serial).copied().unwrap_or(0)
    }

    /// A save spawned at `mark` stored the PIN: the phone may be tried again, unless it was
    /// rejected since.
    fn saved(&mut self, serial: &str, mark: u64) {
        if self.mark(serial) == mark {
            self.now.remove(serial);
        }
    }
}

/// A PIN dialog in flight.
struct Asking {
    task: JoinHandle<Result<Option<Pin>, String>>,
    /// The serial of the phone whose notification was clicked: the PIN goes only to it.
    serial: String,
    /// That phone's `ended` count at the click: an answer after its stretch ended is wiped.
    stretch: u64,
    /// The session that stretch began in (design A16).
    session: u64,
}

/// `serial`'s device record, read off the async workers.
async fn read_record(dir: &Path, serial: &str) -> Option<companion::Record> {
    let (dir, serial) = (dir.to_owned(), serial.to_owned());
    tokio::task::spawn_blocking(move || companion::read_record(&dir, &serial))
        .await
        .ok()
        .flatten()
}

/// Runs `write` on `serial`'s record off the async workers, only if the record exists (the
/// prompt never creates one: a serial must not become a known phone because of it). Whether
/// it was written (or needed no change).
async fn write_record<F>(dir: &Path, serial: &str, write: F) -> bool
where
    F: FnOnce(&Path, &str) -> Result<bool> + Send + 'static,
{
    let (dir, serial) = (dir.to_owned(), serial.to_owned());
    tokio::task::spawn_blocking(move || {
        companion::read_record(&dir, &serial).is_some() && write(&dir, &serial).is_ok()
    })
    .await
    .unwrap_or(false)
}

/// Deletes `serial`'s items; on success clears `pin_rejected` if the option is off. Logged.
async fn forget_logged(wallet: &Wallet, dir: &Path, serial: &str) {
    match wallet.forget(serial).await {
        Ok(count) => {
            tracing::info!(serial, count, "saved PIN: forgotten");
            write_record(dir, serial, |dir, serial| {
                companion::clear_pin_rejected(dir, serial, true)
            })
            .await;
        }
        Err(error) => tracing::warn!(serial, why = %error, "saved PIN: forget failed"),
    }
}

/// The lookup: under the serial's mutex, read the record, then (only if it wants a saved PIN)
/// the wallet. An owed delete (`pin_rejected`) is tried here and nothing is used.
async fn lookup(mutex: Arc<AsyncMutex<()>>, wallet: Wallet, dir: PathBuf, serial: &str) -> Lookup {
    let guard = mutex.lock_owned().await;
    let Some(record) = read_record(&dir, serial).await else {
        return Lookup::NotWanted;
    };
    if record.pin_rejected {
        forget_logged(&wallet, &dir, serial).await;
        return Lookup::Rejected;
    }
    if !record.remember_pin {
        return Lookup::NotWanted;
    }
    match wallet.find(serial).await {
        Ok(Found::Pin(pin)) => Lookup::Found(pin, guard),
        Ok(Found::Absent) => Lookup::Absent,
        Ok(Found::Ambiguous(count)) => Lookup::Ambiguous(count),
        Err(error) => Lookup::Unavailable(error),
    }
}

/// The prompt's state between events.
struct Run {
    notices: Notices,
    locks: HashMap<String, PhoneLock>,
    /// The notification server instance the notice ids in `locks` belong to.
    generation: u64,
    asking: Option<Asking>,
    /// Phones clicked while another phone's dialog was open, in click order.
    queued: VecDeque<String>,
    view: watch::Receiver<View>,
    prompt: Prompt,
    pins: mpsc::Sender<PinFor>,
    saved: Option<Saved>,
    rejected: Rejections,
    /// Wallet lookups, each with its serial and the stretch it was started for.
    lookups: JoinSet<LookupDone>,
    /// A lookup task's serial and stretch, for a lookup that died.
    lookup_ids: HashMap<tokio::task::Id, (String, u64)>,
    /// Saves, forgets and record writes; a save that stored the PIN returns its serial and
    /// the phone's rejection count when it was spawned.
    chores: JoinSet<Option<(String, u64)>>,
    /// Per serial: every wallet task locks it first (Decision 12), in start order.
    mutexes: HashMap<String, Arc<AsyncMutex<()>>>,
    /// The last hand-off number given (design A18).
    handoffs: u64,
    /// Where the answers to agents' asks go (the hub's run loop); `None`: nowhere.
    agent: Option<mpsc::UnboundedSender<AgentUnlock>>,
    /// An answer found no receiver (logged once).
    agent_gone: bool,
}

impl Run {
    fn lock(&mut self, serial: &str) -> &mut PhoneLock {
        self.locks.entry(serial.to_owned()).or_default()
    }

    fn stretch_open(&self, serial: &str) -> bool {
        self.locks.get(serial).is_some_and(|lock| lock.stretch)
    }

    fn remember(&self, serial: &str) -> bool {
        self.view
            .borrow()
            .phone(serial)
            .is_some_and(|phone| phone.remember_pin)
    }

    fn attempt_limit(&self) -> Duration {
        self.saved
            .as_ref()
            .map_or(ATTEMPT_LIMIT, |saved| saved.attempt_limit)
    }

    fn mutex(&mut self, serial: &str) -> Arc<AsyncMutex<()>> {
        self.mutexes.entry(serial.to_owned()).or_default().clone()
    }

    async fn show(&mut self, serial: &str, notice: (String, String), label: &str) {
        show(
            &mut self.notices,
            &mut self.generation,
            &mut self.locks,
            serial,
            notice,
            label,
        )
        .await;
    }

    /// Today's "Unlock your <phone>" notice, if its stretch is open.
    async fn show_locked(&mut self, serial: &str) {
        if self.stretch_open(serial) {
            let name = phone_name(&self.view, serial);
            self.show(serial, locked_notice(&name), "Enter PIN…").await;
        }
    }

    /// Starts the PIN dialog for phone `serial` (its serial pinned to the answer), if its
    /// stretch is open and no attempt of it (saved or typed) is in flight (then the click
    /// waits for it, Decision 8, design A15). The caller makes sure no other dialog is open.
    fn begin_asking(&mut self, serial: &str, from: &str) -> Option<Asking> {
        let Some(lock) = self.locks.get_mut(serial).filter(|lock| lock.stretch) else {
            tracing::info!(
                serial,
                from,
                "unlock asked for a phone that isn't locked; no PIN dialog"
            );
            return None;
        };
        if lock.auto.busy() {
            tracing::info!(
                serial,
                from,
                "the saved PIN is being tried; the PIN dialog waits for it"
            );
            lock.dialog_waiting = true;
            return None;
        }
        // One attempt in flight per phone (design A15): a result is never credited to a PIN
        // typed after the one it answers.
        if lock.typed.is_some() {
            tracing::info!(
                serial,
                from,
                "a typed PIN awaits its result; the PIN dialog waits for it"
            );
            lock.dialog_waiting = true;
            return None;
        }
        let stretch = lock.ended;
        let session = lock.stretch_session;
        let name = phone_name(&self.view, serial);
        let remember = if self.remember(serial) && pin_allowed(serial).is_ok() {
            REMEMBER
        } else {
            ""
        };
        let prompt = self.prompt.clone();
        tracing::info!(serial, from, "asking for the PIN");
        Some(Asking {
            task: tokio::spawn(async move { ask(prompt, name, remember).await }),
            serial: serial.to_owned(),
            stretch,
            session,
        })
    }

    /// A click (notification or tray) for phone `serial`: its dialog opens now, or after the
    /// open one is answered (queued at most once; a click for the phone already asked does
    /// nothing), or after its automatic attempt.
    fn want_dialog(&mut self, serial: &str, from: &str) {
        match &self.asking {
            Some(open) if open.serial == serial => {
                tracing::debug!(serial, from, "its PIN dialog is already open");
            }
            Some(open) => {
                if !self.queued.iter().any(|s| s == serial) {
                    tracing::info!(
                        serial,
                        from,
                        asking = open.serial,
                        "another PIN dialog is open; this one waits"
                    );
                    self.queued.push_back(serial.to_owned());
                }
            }
            None => self.asking = self.begin_asking(serial, from),
        }
    }

    /// An attempt of `serial` (saved or typed) made for stretch `of` ended (`why`, a value of
    /// [`unlock_detail`]): the asks of that stretch are answered `Waiting` with `why`, those of
    /// a newer stretch with their own stretch's detail ([`stretch_detail`]); `of` `None`: every
    /// ask with `why`. A dialog clicked during it opens now (Decision 8, design A15).
    fn attempt_over(&mut self, serial: &str, why: &'static str, of: Option<u64>) {
        let Some(lock) = self.locks.get_mut(serial) else {
            return;
        };
        let asks = std::mem::take(&mut lock.asks);
        let dialog = std::mem::take(&mut lock.dialog_waiting) && lock.stretch;
        let own = stretch_detail(lock);
        for (ask, stretch) in asks {
            let detail = if of.is_none_or(|of| of == stretch) {
                why
            } else {
                own
            };
            self.answer_ask(ask, UnlockOutcome::Waiting, Some(detail));
        }
        if dialog {
            self.want_dialog(serial, "after the saved PIN");
        }
    }

    /// One answer to an agent's ask. With no receiver it is dropped (logged once).
    fn answer_ask(&mut self, ask: u64, outcome: UnlockOutcome, detail: Option<&'static str>) {
        let sent = self.agent.as_ref().is_some_and(|agent| {
            agent
                .send(AgentUnlock {
                    ask,
                    outcome,
                    detail,
                })
                .is_ok()
        });
        if !sent && !std::mem::replace(&mut self.agent_gone, true) {
            tracing::debug!(ask, "no receiver for agents' unlock answers; dropped");
        }
    }

    /// An agent's `unlock_phone` read `serial` locked (Plan 8b): answered at once unless an
    /// attempt is in flight (then by its end, [`Self::attempt_over`] or [`Self::end_stretch`]).
    /// Never a lookup, a hand-off or a dialog.
    async fn on_agent_ask(&mut self, serial: String, ask: u64) {
        let lock = self.lock(&serial);
        if !lock.stretch {
            // The helper's `locked` reached the prompt before this ask: the stretch has ended
            // since.
            self.answer_ask(ask, UnlockOutcome::Unlocked, None);
            return;
        }
        if lock.auto.busy() || lock.typed.is_some() {
            let stretch = lock.ended;
            lock.asks.push((ask, stretch));
            return;
        }
        let detail = stretch_detail(lock);
        // Only when no notice of this phone is on screen: Plan 7's failure notices ("Lantern
        // forgot it", "Check the phone before trying again", "Try again") stay as they are.
        if lock.shown == 0 {
            self.show_locked(&serial).await;
        }
        self.answer_ask(ask, UnlockOutcome::Waiting, Some(detail));
    }

    async fn on_locked(&mut self, serial: String, reason: LockReason) {
        let lock = self.lock(&serial);
        if lock.stretch {
            return;
        }
        lock.stretch = true;
        lock.stretch_session = lock.session;
        lock.auto_used = false;
        let stretch = lock.ended;
        let ready = !lock.auto.busy() && lock.typed.is_none();
        let wanted = self.saved.is_some()
            && self.remember(&serial)
            && pin_allowed(&serial).is_ok()
            && !self.rejected.contains(&serial);
        let try_saved = wanted && ready;
        self.lock(&serial).skipped = wanted && !ready;
        if try_saved {
            tracing::info!(serial, ?reason, "phone locked: looking for its saved PIN");
            let saved = self.saved.clone().expect("checked");
            let mutex = self.mutex(&serial);
            self.lock(&serial).auto = Auto::Looking { stretch };
            let looked_up = serial.clone();
            let task = self.lookups.spawn(async move {
                let found = lookup(mutex, saved.wallet, saved.state_dir, &looked_up).await;
                (looked_up, stretch, found)
            });
            // The serial is otherwise only known from the task's own result: kept for a task
            // that died.
            self.lookup_ids.insert(task.id(), (serial, stretch));
        } else {
            tracing::info!(serial, ?reason, "phone locked: asking for its PIN");
            // Design A3: an owed delete is retried at each stretch start too, whether or not
            // the option is on, while no attempt of this phone is in flight.
            if ready {
                self.retry_owed(serial.clone());
            }
            self.show_locked(&serial).await;
        }
    }

    async fn on_lookup(&mut self, serial: String, stretch: u64, found: Lookup) {
        let usable = {
            let remember = self.remember(&serial);
            let rejected = self.rejected.contains(&serial);
            let lock = self.lock(&serial);
            // The stretch recorded when the lookup started.
            let recorded = match std::mem::take(&mut lock.auto) {
                Auto::Looking { stretch } => stretch,
                _ => stretch,
            };
            if !lock.stretch || lock.ended != recorded || recorded != stretch {
                Err("stretch ended")
            } else if !remember {
                Err("option off")
            } else if rejected {
                Err("rejected")
            } else {
                Ok(())
            }
        };
        let why = match (found, usable) {
            (Lookup::Found(pin, guard), Ok(())) => {
                let dir = self.saved.as_ref().expect("a lookup").state_dir.clone();
                // Decision 16: on record before the PIN leaves the prompt; nothing is sent
                // when that write fails.
                if !write_record(&dir, &serial, companion::set_pin_rejected).await {
                    drop(pin);
                    drop(guard);
                    "record not written".to_owned()
                } else {
                    let session = self.lock(&serial).stretch_session;
                    self.handoffs += 1;
                    let handoff = self.handoffs;
                    let handed = PinFor {
                        serial: serial.clone(),
                        pin,
                        saved: true,
                        session,
                        handoff,
                    };
                    match self.hand_on(handed).await {
                        Ok(()) => {
                            let lock = self.lock(&serial);
                            lock.auto = Auto::Sent {
                                since: Instant::now(),
                                held: guard,
                                handoff,
                                stretch,
                            };
                            lock.auto_used = true;
                            tracing::info!(serial, "saved PIN: handed to the session");
                            return;
                        }
                        Err(handed) => {
                            // The PIN is dropped (wiped) here.
                            drop(handed);
                            write_record(&dir, &serial, companion::clear_pin_rejected_if_on).await;
                            drop(guard);
                            "busy".to_owned()
                        }
                    }
                }
            }
            (Lookup::Found(pin, guard), Err(why)) => {
                drop(pin);
                drop(guard);
                why.to_owned()
            }
            (_, Err("stretch ended")) => "stretch ended".to_owned(),
            (Lookup::NotWanted, _) => "option off".to_owned(),
            (Lookup::Rejected, _) => "rejected".to_owned(),
            (Lookup::Absent, _) => "no saved PIN".to_owned(),
            (Lookup::Ambiguous(count), _) => format!("{count} items"),
            (Lookup::Unavailable(error), _) => error.to_string(),
        };
        tracing::info!(serial, why, "saved PIN: not used");
        self.show_locked(&serial).await;
        self.attempt_over(&serial, unlock_detail::NO_SAVED_PIN, Some(stretch));
    }

    /// A lookup task that died (it never panics; an abort only at shutdown).
    async fn lookup_died(&mut self, lookup: Option<(String, u64)>) {
        tracing::warn!("saved PIN: the lookup task failed");
        if let Some((serial, stretch)) = lookup {
            let lock = self.lock(&serial);
            lock.auto = Auto::Idle;
            self.show_locked(&serial).await;
            self.attempt_over(&serial, unlock_detail::NO_SAVED_PIN, Some(stretch));
        }
    }

    /// A lookup task finished (or died): [`Self::on_lookup`] or [`Self::lookup_died`].
    async fn on_lookup_done(
        &mut self,
        done: Option<Result<(tokio::task::Id, LookupDone), JoinError>>,
    ) {
        match done {
            Some(Ok((id, (serial, stretch, found)))) => {
                self.lookup_ids.remove(&id);
                self.on_lookup(serial, stretch, found).await;
            }
            Some(Err(error)) => {
                let lookup = self.lookup_ids.remove(&error.id());
                self.lookup_died(lookup).await;
            }
            None => {}
        }
    }

    /// The stretch ended in an unlock (`Unlocked` or an `ok` result): today's path. It
    /// leaves `auto` and `typed` alone (their result may still come).
    async fn end_stretch(&mut self, serial: &str) {
        let lock = self.lock(serial);
        if lock.stretch || lock.shown != 0 {
            tracing::info!(serial, "phone unlocked");
        }
        lock.stretch = false;
        lock.ended += 1;
        lock.dialog_waiting = false;
        let shown = std::mem::take(&mut lock.shown);
        let asks = std::mem::take(&mut lock.asks);
        for (ask, _) in asks {
            self.answer_ask(ask, UnlockOutcome::Unlocked, None);
        }
        self.notices.close(shown).await;
        // A click queued for it is void: its next stretch asks again.
        self.queued.retain(|s| s != serial);
    }

    /// The saved PIN was refused or may have been typed (a result, or the attempt limit):
    /// on record, in the reject set, then deleted (Decision 16's order).
    async fn saved_failed(
        &mut self,
        serial: &str,
        outcome: AutoOutcome,
        held: OwnedMutexGuard<()>,
    ) {
        let saved = self.saved.clone().expect("an automatic attempt");
        self.rejected.insert(serial);
        if outcome == AutoOutcome::Wrong {
            tracing::info!(serial, "saved PIN: rejected by the phone; forgetting it");
        } else {
            tracing::info!(serial, "saved PIN: unlock not confirmed; forgetting it");
        }
        // In the loop itself, not behind the mutex: a stop that aborts the chores can't lose
        // it. A failed write is logged and the delete still runs.
        if !write_record(&saved.state_dir, serial, companion::set_pin_rejected).await {
            tracing::warn!(serial, "saved PIN: pin_rejected not written");
        }
        drop(held);
        let mutex = self.mutex(serial);
        let serial_owned = serial.to_owned();
        self.chores.spawn(async move {
            let _queue = mutex.lock().await;
            forget_logged(&saved.wallet, &saved.state_dir, &serial_owned).await;
            None
        });
        if self.stretch_open(serial) {
            let name = phone_name(&self.view, serial);
            let notice = if outcome == AutoOutcome::Wrong {
                saved_failed_notice(&name)
            } else {
                failed_notice(&name, Some("unlock not confirmed"))
            };
            self.show(serial, notice, "Enter PIN…").await;
        }
    }

    async fn on_result(&mut self, serial: String, ok: bool, reason: Option<String>) {
        let lock = self.lock(&serial);
        // Decision 15: a result after its attempt expired belongs to no attempt. `"busy"`
        // answers the newest PIN, so it doesn't use up the marker.
        if lock.orphan && reason.as_deref() != Some("busy") {
            lock.orphan = false;
            // The PIN typed meanwhile can't be credited with anything now: dropped unsaved,
            // so its expiry can't arm the marker again (design A15).
            let dropped = lock.typed.take().map(|typed| typed.stretch);
            tracing::info!(
                serial,
                reason = reason.as_deref().unwrap_or(""),
                "unlock result for no attempt"
            );
            if dropped.is_some() {
                tracing::info!(serial, "the typed PIN's result is unknown; it is dropped");
            }
            if ok {
                self.end_stretch(&serial).await;
            } else if let Some(stretch) = dropped {
                // That result belongs to the expired attempt: its reason says nothing about
                // the dropped PIN (design A15).
                self.attempt_over(&serial, "unlock not confirmed", Some(stretch));
            }
            return;
        }
        if matches!(lock.auto, Auto::Sent { .. }) {
            let Auto::Sent { held, stretch, .. } = std::mem::take(&mut lock.auto) else {
                unreachable!("checked");
            };
            let dir = self.saved.as_ref().expect("an attempt").state_dir.clone();
            match auto_outcome(ok, reason.as_deref()) {
                AutoOutcome::Unlocked => {
                    if !write_record(&dir, &serial, companion::clear_pin_rejected_if_on).await {
                        tracing::warn!(serial, "saved PIN: pin_rejected not cleared");
                    }
                    tracing::info!(serial, "saved PIN: unlocked the phone");
                    drop(held);
                    self.end_stretch(&serial).await;
                }
                outcome @ (AutoOutcome::Wrong | AutoOutcome::MaybeTyped) => {
                    self.saved_failed(&serial, outcome, held).await;
                }
                AutoOutcome::Untyped => {
                    if !write_record(&dir, &serial, companion::clear_pin_rejected_if_on).await {
                        tracing::warn!(serial, "saved PIN: pin_rejected not cleared");
                    }
                    tracing::info!(
                        serial,
                        reason = reason.as_deref().unwrap_or(""),
                        "saved PIN: not typed, kept"
                    );
                    drop(held);
                    self.show_locked(&serial).await;
                }
            }
            self.attempt_over(&serial, unlock_detail::of(reason.as_deref()), Some(stretch));
            return;
        }
        let typed = lock.typed.take();
        let was_typed = typed.as_ref().map(|typed| typed.stretch);
        if let Some(typed) = typed {
            self.typed_result(&serial, ok, reason.as_deref(), typed);
        }
        let why = unlock_detail::of(reason.as_deref());
        self.result_as_today(serial.clone(), ok, reason).await;
        if let Some(stretch) = was_typed {
            self.attempt_over(&serial, why, Some(stretch));
        }
    }

    /// A typed PIN's result: saved after a clean `ok` with the option on (Decision 9).
    fn typed_result(&mut self, serial: &str, ok: bool, reason: Option<&str>, typed: Typed) {
        let Typed { keep, .. } = typed;
        let Some(keep) = keep else { return };
        let Some(saved) = self.saved.clone() else {
            return;
        };
        if !save_after(ok, reason) || !self.remember(serial) || pin_allowed(serial).is_err() {
            return;
        }
        let label = format!("Lantern PIN for {}", phone_name(&self.view, serial));
        let mark = self.rejected.mark(serial);
        let mutex = self.mutex(serial);
        let serial = serial.to_owned();
        self.chores.spawn(async move {
            let _queue = mutex.lock().await;
            let wanted = read_record(&saved.state_dir, &serial)
                .await
                .is_some_and(|record| record.remember_pin);
            // Read again now that it holds the queue (design A14): switched off meanwhile,
            // nothing is stored.
            if !wanted {
                tracing::info!(serial, "saved PIN: not stored (option off)");
                return None;
            }
            let stored = saved.wallet.save(&serial, &label, &keep).await;
            drop(keep);
            match stored {
                Ok(()) => {
                    // Only while the option is still on (design A14): switched off during
                    // the save, the delete stays owed.
                    write_record(
                        &saved.state_dir,
                        &serial,
                        companion::clear_pin_rejected_if_on,
                    )
                    .await;
                    tracing::info!(serial, "saved PIN: stored");
                    Some((serial, mark))
                }
                Err(error) => {
                    tracing::warn!(serial, why = %error, "saved PIN: not stored");
                    None
                }
            }
        });
    }

    /// A result that is not an automatic attempt's: shown as before Plan 7.
    async fn result_as_today(&mut self, serial: String, ok: bool, reason: Option<String>) {
        if ok {
            self.end_stretch(&serial).await;
            return;
        }
        tracing::info!(
            serial,
            reason = reason.as_deref().unwrap_or(""),
            "unlock failed"
        );
        if !self.stretch_open(&serial) {
            // Its stretch already ended (unlocked by hand): nothing to retry.
            tracing::info!(
                serial,
                "the lock stretch already ended; the failure is not shown"
            );
            return;
        }
        let name = phone_name(&self.view, &serial);
        let notice = failed_notice(&name, reason.as_deref());
        self.show(&serial, notice, "Try again").await;
    }

    /// The hub did not send the PIN of hand-off `handoff` (session `session`): only the saved
    /// attempt or typed PIN of this phone with that hand-off number is affected; any other
    /// changes nothing (design A18; two stretches of one session share the session number).
    /// A lookup still running has handed nothing on, so it never matches.
    async fn on_not_sent(&mut self, serial: String, session: u64, handoff: u64) {
        let lock = self.lock(&serial);
        let saved = matches!(lock.auto, Auto::Sent { handoff: h, .. } if h == handoff);
        let typed = matches!(&lock.typed, Some(typed) if typed.handoff == handoff);
        if !saved && !typed {
            tracing::debug!(
                serial,
                session,
                handoff,
                "a PIN not sent belongs to no attempt in flight; nothing changes"
            );
            return;
        }
        if saved {
            let Auto::Sent { held, stretch, .. } = std::mem::take(&mut lock.auto) else {
                unreachable!("checked");
            };
            let dir = self.saved.as_ref().expect("an attempt").state_dir.clone();
            if !write_record(&dir, &serial, companion::clear_pin_rejected_if_on).await {
                tracing::warn!(serial, "saved PIN: pin_rejected not cleared");
            }
            drop(held);
            tracing::info!(serial, why = "not sent", "saved PIN: not used");
            self.show_locked(&serial).await;
            self.attempt_over(&serial, "unlock failed", Some(stretch));
        } else if let Some(typed) = lock.typed.take() {
            tracing::debug!(serial, "the typed PIN was not sent");
            self.attempt_over(&serial, "unlock failed", Some(typed.stretch));
        }
    }

    /// The earliest attempt deadline.
    fn next_expiry(&self) -> Option<Instant> {
        let limit = self.attempt_limit();
        self.locks
            .values()
            .flat_map(|lock| {
                let sent = match &lock.auto {
                    Auto::Sent { since, .. } => Some(*since + limit),
                    _ => None,
                };
                sent.into_iter()
                    .chain(lock.typed.as_ref().map(|typed| typed.since + limit))
            })
            .min()
    }

    /// Attempts with no result within the limit: a saved one counts as maybe typed
    /// (Decision 2), a typed one is dropped; either way the phone's late result belongs to
    /// no attempt (Decision 15).
    async fn expire(&mut self) {
        let now = Instant::now();
        let limit = self.attempt_limit();
        let due: Vec<String> = self
            .locks
            .iter()
            .filter(|(_, lock)| {
                matches!(&lock.auto, Auto::Sent { since, .. } if *since + limit <= now)
                    || lock.typed.as_ref().is_some_and(|t| t.since + limit <= now)
            })
            .map(|(serial, _)| serial.clone())
            .collect();
        for serial in due {
            let lock = self.lock(&serial);
            lock.orphan = true;
            let typed_due = lock
                .typed
                .as_ref()
                .filter(|t| t.since + limit <= now)
                .map(|t| t.stretch);
            if typed_due.is_some() {
                lock.typed = None;
                tracing::info!(serial, "no unlock result in time; the typed PIN is dropped");
            }
            let lock = self.lock(&serial);
            if matches!(&lock.auto, Auto::Sent { since, .. } if *since + limit <= now) {
                let Auto::Sent { held, stretch, .. } = std::mem::take(&mut lock.auto) else {
                    unreachable!("checked");
                };
                tracing::info!(serial, "saved PIN: no unlock result in time");
                self.saved_failed(&serial, AutoOutcome::MaybeTyped, held)
                    .await;
                self.attempt_over(&serial, "unlock not confirmed", Some(stretch));
            }
            if let Some(stretch) = typed_due {
                self.attempt_over(&serial, "unlock not confirmed", Some(stretch));
            }
        }
    }

    /// A new session of `serial`: no result crosses it (Decision 15, design A15). Its attempts
    /// still in flight belong to a session that can no longer answer: a saved one takes the
    /// "maybe typed" path now, a typed one is dropped unsaved; neither arms the marker. Then
    /// an owed delete.
    async fn on_connected(&mut self, serial: String) {
        if let Some(lock) = self.locks.get_mut(&serial) {
            lock.orphan = false;
            if lock.typed.take().is_some() {
                tracing::info!(serial, "a new session: the typed PIN is dropped unsaved");
            }
            let sent = match std::mem::take(&mut lock.auto) {
                Auto::Sent { held, .. } => Some(held),
                other => {
                    lock.auto = other;
                    None
                }
            };
            if let Some(held) = sent {
                tracing::info!(serial, "saved PIN: a new session before its result");
                self.saved_failed(&serial, AutoOutcome::MaybeTyped, held)
                    .await;
            }
            // The hub has answered this phone's waiting agents `session_ended` already.
            self.attempt_over(&serial, "unlock not confirmed", None);
        }
        self.tidy(serial, false);
    }

    /// A stretch start without a lookup: the delete owed on record (`pin_rejected`) runs under
    /// the serial's mutex; a record without it touches no wallet.
    fn retry_owed(&mut self, serial: String) {
        let Some(saved) = self.saved.clone() else {
            return;
        };
        let mutex = self.mutex(&serial);
        self.chores.spawn(async move {
            let _queue = mutex.lock().await;
            let owed = read_record(&saved.state_dir, &serial)
                .await
                .is_some_and(|record| record.pin_rejected);
            if owed {
                forget_logged(&saved.wallet, &saved.state_dir, &serial).await;
            }
            None
        });
    }

    /// `Connected` or `Forget`: an owed delete (or a requested one) under the serial's mutex,
    /// so it waits for an attempt in flight (Decision 16).
    fn tidy(&mut self, serial: String, forget: bool) {
        let Some(saved) = self.saved.clone() else {
            return;
        };
        let rejected = self.rejected.contains(&serial);
        let mutex = self.mutex(&serial);
        self.chores.spawn(async move {
            let _queue = mutex.lock().await;
            // Design A19: a forget that was asked for is owed until the wallet confirms it, so
            // one that meets a closed wallet is retried at the next session or stretch start
            // (only when the record exists; the confirmed delete clears it, the option off).
            if forget && !write_record(&saved.state_dir, &serial, companion::set_pin_rejected).await
            {
                tracing::debug!(serial, "saved PIN: the forget is not on record");
            }
            let owed = read_record(&saved.state_dir, &serial)
                .await
                .is_some_and(|record| record.pin_rejected);
            if forget || owed || rejected {
                forget_logged(&saved.wallet, &saved.state_dir, &serial).await;
            }
            None
        });
    }

    /// Hands a PIN to the run loop: the queue has one slot; a PIN that finds it full waits up
    /// to [`HANDOFF_WAIT`] for it (rule (n)), and the prompt handles no other event meanwhile.
    /// Not taken in time (or the run loop gone): the PIN comes back for the caller to wipe.
    async fn hand_on(&self, handed: PinFor) -> Result<(), PinFor> {
        match tokio::time::timeout(HANDOFF_WAIT, self.pins.reserve()).await {
            Ok(Ok(permit)) => {
                permit.send(handed);
                Ok(())
            }
            _ => Err(handed),
        }
    }

    async fn on_answer(&mut self, answer: Result<Result<Option<Pin>, String>, JoinError>) {
        let Asking {
            serial,
            stretch: asked_in,
            session,
            ..
        } = self.asking.take().expect("guarded");
        let ended = self.locks.get(&serial).map_or(0, |lock| lock.ended);
        match answer {
            Ok(Ok(Some(pin))) if asked_in != ended => {
                drop(pin);
                tracing::info!(
                    serial,
                    "the lock stretch ended during the PIN dialog; PIN dropped"
                );
            }
            Ok(Ok(Some(pin))) => {
                let keep =
                    (self.saved.is_some() && self.remember(&serial)).then(|| pin.duplicate());
                self.handoffs += 1;
                let handoff = self.handoffs;
                let handed = PinFor {
                    serial: serial.clone(),
                    pin,
                    saved: false,
                    session,
                    handoff,
                };
                match self.hand_on(handed).await {
                    Ok(()) => {
                        self.lock(&serial).typed = Some(Typed {
                            keep,
                            since: Instant::now(),
                            handoff,
                            stretch: asked_in,
                        });
                        tracing::info!(serial, "PIN handed to the session");
                    }
                    // The Pin inside the error and `keep` are dropped (wiped) here.
                    Err(_) => {
                        drop(keep);
                        tracing::warn!(serial, "PIN not sent: an unlock is already pending")
                    }
                }
            }
            Ok(Ok(None)) => {}
            Ok(Err(message)) => {
                tracing::warn!(serial, message, "PIN not sent");
                let name = phone_name(&self.view, &serial);
                let notice = (format!("Couldn't unlock {name}"), escape_markup(&message));
                self.show(&serial, notice, "Try again").await;
            }
            Err(error) => tracing::warn!(%error, "PIN dialog task failed"),
        }
        // The next phone clicked meanwhile (still in the stretch it was clicked in) gets its
        // dialog.
        while self.asking.is_none() {
            let Some(next) = self.queued.pop_front() else {
                break;
            };
            self.asking = self.begin_asking(&next, "queued");
        }
    }

    async fn on_event(&mut self, event: LockEvent, exe: &Path) {
        match event {
            LockEvent::Locked { serial, reason } => self.on_locked(serial, reason).await,
            LockEvent::Result { serial, ok, reason } => self.on_result(serial, ok, reason).await,
            LockEvent::Unlocked { serial } => self.end_stretch(&serial).await,
            LockEvent::Reopen { serial, apps } => reopen(exe, &serial, apps),
            LockEvent::NotSent {
                serial,
                session,
                handoff,
            } => self.on_not_sent(serial, session, handoff).await,
            LockEvent::Connected { serial, session } => {
                self.lock(&serial).session = session;
                self.on_connected(serial).await
            }
            LockEvent::Forget { serial } => self.tidy(serial, true),
            LockEvent::AgentAsk { serial, ask } => self.on_agent_ask(serial, ask).await,
        }
    }
}

/// `{remember}` in the dialog's text while the option is on (Decision 5).
const REMEMBER: &str = ". Lantern will remember it.";

/// Shows the unlock notifications and the PIN dialog, hands valid PINs to `pins` with the
/// serial of the phone they were asked for (the run loop sends each as one `unlock` frame,
/// only to that phone) and reopens blocked apps after an unlock, until `events` closes.
///
/// Every phone has its own lock stretch and its own notice: a phone's events never touch
/// another phone's notice. The dialog opens on a notice's action or on a [`Request`] (the
/// tray's Unlock row), only for a phone whose stretch is open, and one at a time across
/// phones: a click for another phone while a dialog is open waits (once per phone) and its
/// dialog opens after the answer if that phone is still in that stretch. The answer goes only
/// to the phone it was asked for, and only in the stretch it was asked in; a failed result
/// after its stretch ended is only logged. When `events` closes, every notice still shown is
/// closed. Without a notification server it logs one warning and carries on.
///
/// With `saved`, a phone whose option is on is unlocked with its saved PIN once per stretch
/// (no notice unless that fails), and a typed PIN that cleanly unlocks it is saved. The
/// wallet runs only in spawned tasks; the record writes that guard against a repeated PIN
/// run in this loop.
///
/// An agent's [`LockEvent::AgentAsk`] is answered on `agent` (Plan 8b): at once when no
/// attempt is in flight, else when that attempt ends.
#[allow(clippy::too_many_arguments)]
pub async fn run(
    conn: Connection,
    mut events: mpsc::UnboundedReceiver<LockEvent>,
    requests: Requests,
    view: watch::Receiver<View>,
    pins: mpsc::Sender<PinFor>,
    exe: PathBuf,
    prompt: Prompt,
    saved: Option<Saved>,
    agent: Option<mpsc::UnboundedSender<AgentUnlock>>,
) -> Result<()> {
    let (notices, mut actions) = Notices::new(conn).await?;
    let generation = notices.server_generation();
    let mut run = Run {
        notices,
        locks: HashMap::new(),
        generation,
        asking: None,
        queued: VecDeque::new(),
        view,
        prompt,
        pins,
        saved,
        rejected: Rejections::default(),
        lookups: JoinSet::new(),
        lookup_ids: HashMap::new(),
        chores: JoinSet::new(),
        mutexes: HashMap::new(),
        handoffs: 0,
        agent,
        agent_gone: false,
    };
    let mut requests = requests.0;
    // Whether `requests` can still deliver (every Request dropped: stop polling it).
    let mut requestable = true;
    loop {
        let expiry = run.next_expiry();
        // Lock events first (C4): a tray click or notice action already queued behind its
        // phone's `Locked` must find the stretch open. The other branches are edges or bounded
        // per-stretch work, so the bias starves nothing.
        tokio::select! {
            biased;
            event = events.recv() => {
                let Some(event) = event else { break };
                run.on_event(event, &exe).await;
            }
            message = actions.next() => {
                let Some(Ok(message)) = message else { continue };
                // Only the notification server's own signal counts, for a notification of ours.
                let Some(Signal::Action { id, key: action }) = run.notices.signal(&message) else { continue };
                if id == 0 || action != ACTION {
                    continue;
                }
                let Some(serial) = run.locks.iter().find(|(_, lock)| lock.shown == id).map(|(s, _)| s.clone()) else {
                    continue;
                };
                run.want_dialog(&serial, "notification");
            }
            request = requests.recv(), if requestable => {
                let Some(serial) = request else {
                    requestable = false;
                    continue;
                };
                // The tray shows its row only while that phone is locked; a click that raced
                // the unlock opens nothing.
                if !run.stretch_open(&serial) {
                    tracing::info!(serial, "unlock requested while that phone isn't locked; no PIN dialog");
                    continue;
                }
                run.want_dialog(&serial, "tray");
            }
            answer = async { (&mut run.asking.as_mut().expect("guarded").task).await }, if run.asking.is_some() => {
                run.on_answer(answer).await;
            }
            done = run.lookups.join_next_with_id(), if !run.lookups.is_empty() => {
                run.on_lookup_done(done).await;
            }
            done = run.chores.join_next(), if !run.chores.is_empty() => {
                // A save that stored the PIN: its phone may be tried again.
                if let Some(Ok(Some((serial, mark)))) = done {
                    run.rejected.saved(&serial, mark);
                }
            }
            () = sleep_until(expiry.unwrap_or_else(Instant::now)), if expiry.is_some() => {
                run.expire().await;
            }
        }
    }
    // lanternd is stopping: an open PIN dialog is killed (its future dropped: kill_on_drop,
    // the buffer wiped), so it can't hold the shutdown and its answer goes nowhere.
    if let Some(open) = run.asking.take() {
        tracing::info!(
            serial = open.serial,
            "lanternd is stopping: the PIN dialog is closed"
        );
        open.task.abort();
    }
    // An attempt in flight keeps its pre-written `pin_rejected` (Decision 16): its delete is
    // owed to that phone's next connection or stretch. Wallet work is aborted, never awaited.
    for (serial, lock) in &run.locks {
        if matches!(lock.auto, Auto::Sent { .. }) {
            tracing::info!(
                serial,
                "lanternd is stopping during a saved-PIN attempt; it is forgotten next time"
            );
        }
    }
    run.lookups.abort_all();
    run.chores.abort_all();
    // No notice may outlive lanternd (each close is bounded, 5 s).
    let Run {
        notices, mut locks, ..
    } = run;
    for (serial, lock) in locks.iter_mut() {
        if lock.shown != 0 {
            tracing::debug!(serial, id = lock.shown, "closing the unlock notice at exit");
        }
        notices.close(std::mem::take(&mut lock.shown)).await;
        // The held guards go with it.
        lock.auto = Auto::Idle;
    }
    Ok(())
}

/// The command that reopens one of his blocked apps: `exe open --phone serial [--user N] --
/// pkg` built by `base`, as one of his opens ([`crate::daemon::open_command`]): no activation
/// token, and an agent marker or token inherited from lanternd's environment is removed (an
/// agent's blocked open is reopened by the run loop as an agent's, never here).
pub(crate) fn reopen_command(
    base: impl FnOnce(&std::path::Path, &[String]) -> std::process::Command,
    exe: &std::path::Path,
    serial: &str,
    pkg: &str,
    user: u32,
) -> std::process::Command {
    crate::daemon::open_command(base, exe, serial, pkg, user, None, false)
}

/// Runs `exe open --phone serial [--user N] -- pkg` for each of his apps (not waiting for the
/// windows), built by [`reopen_command`].
fn reopen(exe: &std::path::Path, serial: &str, apps: Vec<(String, u32)>) {
    for (pkg, user) in apps {
        let exe = exe.to_owned();
        let serial = serial.to_owned();
        tokio::spawn(async move {
            tracing::info!(pkg, user, serial, "reopening after the unlock");
            let log_pkg = pkg.clone();
            // desktop::command's systemctl lookup blocks: keep it off the async workers.
            let spawned = tokio::task::spawn_blocking(move || {
                let command = reopen_command(
                    |exe, args| crate::desktop::command(exe, args),
                    &exe,
                    &serial,
                    &pkg,
                    user,
                );
                tokio::process::Command::from(command)
                    .kill_on_drop(false)
                    .spawn()
            })
            .await;
            match spawned {
                Ok(Ok(mut child)) => {
                    let _ = child.wait().await;
                }
                Ok(Err(error)) => tracing::warn!(%error, pkg = log_pkg, "could not reopen"),
                Err(error) => tracing::warn!(%error, pkg = log_pkg, "reopen task failed"),
            }
        });
    }
}

/// Starts [`run`] on its own session-bus connection (5 s to connect), with the [`Request`]
/// handle the tray holds; agents' asks are answered on `agent`. Without a bus there is no
/// unlock prompt: one warning, and `None`.
pub async fn spawn(
    events: mpsc::UnboundedReceiver<LockEvent>,
    view: watch::Receiver<View>,
    pins: mpsc::Sender<PinFor>,
    agent: mpsc::UnboundedSender<AgentUnlock>,
) -> Option<(JoinHandle<()>, Request)> {
    const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
    let conn = match tokio::time::timeout(TIMEOUT, Connection::session()).await {
        Ok(Ok(conn)) => conn,
        Ok(Err(error)) => {
            tracing::warn!("no unlock prompt: {error}");
            return None;
        }
        Err(_) => {
            tracing::warn!("no unlock prompt: the session bus did not answer within {TIMEOUT:?}");
            return None;
        }
    };
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => {
            tracing::warn!(%error, "no unlock prompt: unknown lantern executable");
            return None;
        }
    };
    let (request, requests) = Request::channel();
    let task = tokio::spawn(async move {
        let prompt = Prompt::kdialog();
        // Without a state dir there are no records, so no saved PIN; the prompt still runs.
        let saved = companion::state_dir().map(|state_dir| Saved {
            wallet: Wallet::session(),
            state_dir,
            attempt_limit: ATTEMPT_LIMIT,
        });
        let agent = Some(agent);
        if let Err(error) = run(
            conn, events, requests, view, pins, exe, prompt, saved, agent,
        )
        .await
        {
            tracing::warn!(error = format!("{error:#}"), "unlock prompt stopped");
        }
    });
    Some((task, request))
}

#[cfg(test)]
mod agent_ask_tests {
    use super::*;
    use std::process::{Child, Command};

    /// A private `dbus-daemon` in a scratch dir (never the real session bus), killed on drop.
    struct PrivateBus {
        child: Child,
        dir: PathBuf,
        address: String,
    }

    impl PrivateBus {
        fn start() -> Self {
            // One dir per bus: the module's tests run in parallel in one process.
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("lantern-unit-bus-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let config = dir.join("bus.conf");
            std::fs::write(
                &config,
                format!(
                    "<busconfig><type>session</type><listen>unix:dir={}</listen>\
                     <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
                     <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>\n",
                    dir.display()
                ),
            )
            .unwrap();
            let mut child = Command::new("dbus-daemon")
                .args(["--nofork", "--print-address=1"])
                .arg(format!("--config-file={}", config.display()))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .expect("run dbus-daemon");
            let mut line = String::new();
            let stdout = child.stdout.take().unwrap();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut line).unwrap();
            let address = line.trim().to_owned();
            assert!(address.starts_with("unix:"), "dbus-daemon printed {line:?}");
            Self {
                child,
                dir,
                address,
            }
        }
    }

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// C4: a tray click already queued together with its phone's `Locked` is honoured. The loop
    /// takes lock events first, so the stretch is open when it reads the click. Both are queued
    /// before `run` starts; an unbiased loop drops the click about 2 times in 7, so 30 rounds
    /// fail almost surely without the bias.
    #[tokio::test(flavor = "multi_thread")]
    async fn queued_locked_comes_before_a_queued_tray_click() {
        tokio::time::timeout(Duration::from_secs(120), async {
            let bus = PrivateBus::start();
            for round in 0..30 {
                let conn = zbus::connection::Builder::address(bus.address.as_str())
                    .unwrap()
                    .build()
                    .await
                    .unwrap();
                let (events, events_rx) = mpsc::unbounded_channel();
                let (request, requests) = Request::channel();
                let (_view_tx, view) = watch::channel(View::default());
                let (pins_tx, mut pins) = mpsc::channel::<PinFor>(1);
                events
                    .send(LockEvent::Locked {
                        serial: "s1".into(),
                        reason: LockReason::Session,
                    })
                    .unwrap();
                request.ask("s1".into());
                let prompt = Prompt {
                    program: "/bin/echo".into(),
                    args: vec!["2468".into()],
                };
                let task = tokio::spawn(run(
                    conn,
                    events_rx,
                    requests,
                    view,
                    pins_tx,
                    PathBuf::from("/bin/false"),
                    prompt,
                    None,
                    None,
                ));
                let got = tokio::time::timeout(Duration::from_secs(3), pins.recv()).await;
                task.abort();
                let pin = got
                    .unwrap_or_else(|_| panic!("round {round}: the queued click opened no dialog"))
                    .expect("pins closed");
                assert_eq!(pin.serial, "s1");
                assert!(!pin.saved, "a dialog's PIN");
                drop(events);
            }
        })
        .await
        .expect("the case did not finish within 120 s");
    }

    /// G5 (fix round 1): a lookup task that died (it never panics in Lantern; forced here)
    /// answers the asks waiting on it; nothing hangs.
    #[tokio::test]
    async fn a_lookup_that_died_answers_its_asks() {
        tokio::time::timeout(Duration::from_secs(20), lookup_died_case())
            .await
            .expect("the case did not finish within 20 s");
    }

    async fn lookup_died_case() {
        let bus = PrivateBus::start();
        let conn = zbus::connection::Builder::address(bus.address.as_str())
            .unwrap()
            .build()
            .await
            .unwrap();
        let (notices, _actions) = Notices::new(conn).await.unwrap();
        let (_view_tx, view) = watch::channel(View::default());
        let (pins, _pins_rx) = mpsc::channel(1);
        let (agent, mut answers) = mpsc::unbounded_channel();
        let mut run = Run {
            notices,
            locks: HashMap::new(),
            generation: 0,
            asking: None,
            queued: VecDeque::new(),
            view,
            prompt: Prompt::kdialog(),
            pins,
            saved: None,
            rejected: Rejections::default(),
            lookups: JoinSet::new(),
            lookup_ids: HashMap::new(),
            chores: JoinSet::new(),
            mutexes: HashMap::new(),
            handoffs: 0,
            agent: Some(agent),
            agent_gone: false,
        };
        let lock = run.lock("s1");
        lock.stretch = true;
        lock.auto = Auto::Looking { stretch: 0 };
        run.on_agent_ask("s1".into(), 7).await;
        assert!(answers.try_recv().is_err(), "held for the lookup");
        let task = run.lookups.spawn(async { panic!("forced lookup death") });
        run.lookup_ids.insert(task.id(), ("s1".into(), 0));
        let done = run.lookups.join_next_with_id().await;
        run.on_lookup_done(done).await;
        assert_eq!(
            answers.try_recv().unwrap(),
            AgentUnlock {
                ask: 7,
                outcome: UnlockOutcome::Waiting,
                detail: Some(unlock_detail::NO_SAVED_PIN),
            }
        );
        assert!(!run.lock("s1").auto.busy());
    }
}

#[cfg(test)]
mod tests {
    /// (g): a save's completion handled after a newer rejection of that phone keeps it
    /// rejected; one spawned after the last rejection lifts it.
    #[test]
    fn late_save_completion_keeps_a_newer_rejection() {
        let mut rejected = super::Rejections::default();
        rejected.insert("s1");
        let early = rejected.mark("s1");
        rejected.insert("s1");
        rejected.saved("s1", early);
        assert!(rejected.contains("s1"), "a newer rejection stays");
        let late = rejected.mark("s1");
        rejected.saved("s1", late);
        assert!(!rejected.contains("s1"));
        // Another phone's rejection doesn't hold this one.
        let mark = rejected.mark("s1");
        rejected.insert("s2");
        rejected.saved("s1", mark);
        assert!(!rejected.contains("s1") && rejected.contains("s2"));
    }

    use super::*;

    #[test]
    fn pin_parse_accepts_4_to_16_digits() {
        assert_eq!(Pin::parse("1234\n".into()).unwrap().digits(), "1234");
        assert_eq!(Pin::parse("1234".into()).unwrap().digits(), "1234");
        let sixteen = "1234567890123456".to_owned();
        assert_eq!(Pin::parse(sixteen.clone()).unwrap().digits(), sixteen);
        for bad in [
            "123",
            "12a4",
            "12345678901234567",
            " 1234",
            "1234\n\n",
            "",
            "١٢٣٤",
        ] {
            assert_eq!(Pin::parse(bad.into()), Err(PIN_FORMAT), "{bad:?}");
        }
    }

    #[test]
    fn pin_debug_is_redacted() {
        let pin = Pin::parse("97531\n".into()).unwrap();
        assert_eq!(format!("{pin:?}"), "Pin(<redacted>)");
        assert_eq!(format!("{:?}", Some(&pin)), "Some(Pin(<redacted>))");
        assert_eq!(format!("{:?}", pin.secret()), "SecretPin(<redacted>)");
        assert_eq!(pin.secret().expose(), "97531");
    }

    #[test]
    fn pin_drop_zeroes() {
        LEAK.with(|leak| leak.set(true));
        let pin = Pin::parse("8642097\n".into()).unwrap();
        let (ptr, cap) = pin.buffer();
        assert!(cap >= 8);
        drop(pin);
        // SAFETY: LEAK kept the allocation alive; every byte of it was written.
        let bytes: Vec<u8> = (0..cap)
            .map(|i| unsafe { std::ptr::read_volatile(ptr.add(i)) })
            .collect();
        LEAK.with(|leak| leak.set(false));
        // SAFETY: the leaked buffer, freed once here.
        drop(unsafe { Vec::from_raw_parts(ptr as *mut u8, 0, cap) });
        assert!(bytes.iter().all(|b| *b == 0), "{bytes:?}");
    }

    #[test]
    fn pin_from_secret_takes_exact_digits() {
        assert_eq!(Pin::from_secret(b"2468").unwrap().digits(), "2468");
        let sixteen = b"1234567890123456".to_vec();
        assert_eq!(
            Pin::from_secret(&sixteen).unwrap().digits(),
            "1234567890123456"
        );
        for bad in [
            &b"2468\n"[..],
            b"12a4",
            b"123",
            b"12345678901234567",
            b" 2468",
            b"",
        ] {
            assert_eq!(
                Pin::from_secret(bad),
                Err(PIN_FORMAT),
                "case of length {}",
                bad.len()
            );
        }
    }

    #[test]
    fn pin_from_secret_is_an_exact_copy() {
        let pin = Pin::from_secret(b"123456789").unwrap();
        assert_eq!(pin.digits(), "123456789");
        assert_eq!(pin.buffer().1, 9, "allocated at its exact size");
        for bad in [&b"2468\n"[..], b"12a4", b"123", b""] {
            assert_eq!(Pin::from_secret(bad), Err(PIN_FORMAT));
        }
    }

    #[test]
    fn pin_duplicate_is_a_separate_wiped_buffer() {
        LEAK.with(|leak| leak.set(true));
        let pin = Pin::from_secret(b"2468").unwrap();
        let copy = pin.duplicate();
        assert_eq!(copy, pin);
        let (ptr, cap) = pin.buffer();
        assert_ne!(copy.buffer().0, ptr, "a separate buffer");
        drop(pin);
        // SAFETY: LEAK kept the allocation alive; every byte of it was written.
        let bytes: Vec<u8> = (0..cap)
            .map(|i| unsafe { std::ptr::read_volatile(ptr.add(i)) })
            .collect();
        LEAK.with(|leak| leak.set(false));
        // SAFETY: the leaked buffer, freed once here.
        drop(unsafe { Vec::from_raw_parts(ptr as *mut u8, 0, cap) });
        assert!(bytes.iter().all(|b| *b == 0), "original not wiped");
        assert_eq!(copy.digits(), "2468");
    }

    #[test]
    fn notice_texts() {
        assert_eq!(
            locked_notice("edge 50 pro"),
            (
                "Unlock your edge 50 pro".to_owned(),
                "Lantern can't paste or open apps while edge 50 pro is locked.".to_owned()
            )
        );
        assert_eq!(
            failed_notice("P", Some("wrong PIN")).0,
            "That PIN didn't unlock P"
        );
        let unconfirmed = failed_notice("P", Some("unlock not confirmed"));
        assert_eq!(unconfirmed.0, "Couldn't unlock P");
        assert_eq!(
            unconfirmed.1,
            "Lantern couldn't confirm P unlocked. Check the phone before trying again."
        );
        assert_eq!(
            failed_notice("P", Some("lock screen not reached")),
            (
                "Couldn't unlock P".to_owned(),
                "lock screen not reached".to_owned()
            )
        );
        assert_eq!(failed_notice("P", Some("something new")).1, "something new");
        assert_eq!(failed_notice("P", None).0, "Couldn't unlock P");
    }

    #[test]
    fn reopen_args_name_the_user_only_when_not_0() {
        assert_eq!(reopen_args("com.foo", 0, None), ["open", "--", "com.foo"]);
        assert_eq!(
            reopen_args("com.foo", 10, None),
            ["open", "--user", "10", "--", "com.foo"]
        );
        // `lantern open` parses them back.
        let args = reopen_args("com.foo", 10, None);
        let args: Vec<&str> = args[1..].iter().map(String::as_str).collect();
        let id = crate::window::identity::Identity::parse_args(&args).unwrap();
        assert_eq!((id.pkg.as_str(), id.user), ("com.foo", 10));
    }

    /// Fix 4 N1: the unlock reopens only his blocked opens, as his: an agent marker or an
    /// activation token inherited from lanternd's own environment is removed, and the arguments
    /// are the usual ones.
    #[test]
    fn his_reopen_drops_an_inherited_agent_marker_and_token() {
        let inherited = |exe: &std::path::Path, args: &[String]| {
            let mut command = std::process::Command::new(exe);
            command
                .args(args)
                .env(crate::window::AGENT_WINDOW_ENV, "1")
                .env("XDG_ACTIVATION_TOKEN", "tok-inherited");
            command
        };
        let exe = std::path::Path::new("/usr/bin/lantern-test");
        let command = reopen_command(inherited, exe, "S1", "com.foo", 10);
        let args: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, reopen_args("com.foo", 10, Some("S1")));
        let env = |name: &str| -> Vec<Option<String>> {
            command
                .get_envs()
                .filter(|(k, _)| *k == name)
                .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
                .collect()
        };
        assert_eq!(env(crate::window::AGENT_WINDOW_ENV), [None], "marker kept");
        assert_eq!(env("XDG_ACTIVATION_TOKEN"), [None], "token kept");
    }

    #[test]
    fn reopen_args_name_the_phone() {
        assert_eq!(
            reopen_args("com.foo", 0, Some("20e9318")),
            ["open", "--phone", "20e9318", "--", "com.foo"]
        );
        let args = reopen_args("com.foo", 10, Some("ZD222LMDFV"));
        assert_eq!(
            args,
            [
                "open",
                "--phone",
                "ZD222LMDFV",
                "--user",
                "10",
                "--",
                "com.foo"
            ]
        );
        let args: Vec<&str> = args[1..].iter().map(String::as_str).collect();
        let id = crate::window::identity::Identity::parse_args(&args).unwrap();
        assert_eq!(
            (id.pkg.as_str(), id.user, id.phone.as_deref()),
            ("com.foo", 10, Some("ZD222LMDFV"))
        );
    }

    #[test]
    fn kdialog_prompt_asks_for_a_password() {
        let p = Prompt::kdialog();
        assert_eq!(p.program, PathBuf::from("kdialog"));
        assert_eq!(
            p.args,
            [
                "--title",
                "Lantern",
                "--password",
                "<qt>Enter the PIN for {name}{remember}</qt>"
            ]
        );
    }

    /// Decision 16: the dialog's text is rich text with the phone's name escaped. The program
    /// is a shell that writes its arguments to a scratch file (never the real kdialog).
    #[tokio::test]
    async fn kdialog_prompt_is_escaped_rich_text() {
        let log = std::env::temp_dir().join(format!(
            "lantern-unlock-kdialog-args-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&log);
        let mut prompt = Prompt::kdialog();
        prompt.program = "/bin/sh".into();
        let mut args = vec![
            "-c".to_owned(),
            format!("printf '%s\\n' \"$@\" > '{}'; echo 1234", log.display()),
            "sh".to_owned(),
        ];
        args.extend(Prompt::kdialog().args);
        prompt.args = args;
        let pin = ask(prompt, "A<B".to_owned(), "").await.unwrap().unwrap();
        assert_eq!(pin.digits(), "1234");
        let got = std::fs::read_to_string(&log).unwrap();
        let _ = std::fs::remove_file(&log);
        assert_eq!(
            got.lines().collect::<Vec<_>>(),
            [
                "--title",
                "Lantern",
                "--password",
                "<qt>Enter the PIN for A&lt;B</qt>"
            ]
        );
    }

    #[test]
    fn auto_outcome_table() {
        use AutoOutcome::*;
        for reason in [None, Some("already unlocked"), Some("wrong PIN")] {
            assert_eq!(auto_outcome(true, reason), Unlocked, "{reason:?}");
        }
        assert_eq!(auto_outcome(false, Some("wrong PIN")), Wrong);
        for reason in ["lock screen not reached", "lock state unknown", "busy"] {
            assert_eq!(auto_outcome(false, Some(reason)), Untyped, "{reason}");
        }
        for reason in [
            Some("unlock not confirmed"),
            Some("unlock failed"),
            None,
            Some("something new"),
        ] {
            assert_eq!(auto_outcome(false, reason), MaybeTyped, "{reason:?}");
        }
    }

    #[test]
    fn saved_failed_notice_texts() {
        assert_eq!(
            saved_failed_notice("A&B"),
            (
                "The saved PIN didn't unlock A&B".to_owned(),
                "Lantern forgot it.".to_owned()
            )
        );
    }

    #[test]
    fn save_after_only_clean_ok() {
        assert!(save_after(true, None));
        assert!(!save_after(true, Some("already unlocked")));
        assert!(!save_after(false, None));
        assert!(!save_after(false, Some("wrong PIN")));
    }

    #[test]
    fn attempt_limit_is_60_seconds() {
        assert_eq!(ATTEMPT_LIMIT, Duration::from_secs(60));
    }

    /// The folded minor: the dialog's stdout goes into a fixed 64-byte buffer; more than that
    /// is refused, and the buffer never grew (no unwiped copy left behind).
    #[tokio::test(flavor = "current_thread")]
    async fn dialog_read_caps_at_64_bytes() {
        let digits = "1".repeat(200);
        let prompt = Prompt {
            program: "/bin/echo".into(),
            args: vec![digits],
        };
        ASK_CAPACITY.with(|c| c.set(0));
        assert_eq!(ask(prompt, "P".into(), "").await.unwrap_err(), PIN_FORMAT);
        assert_eq!(ASK_CAPACITY.with(|c| c.get()), 64);
        // A PIN still fits, in the same fixed buffer.
        let prompt = Prompt {
            program: "/bin/echo".into(),
            args: vec!["1234567890123456".into()],
        };
        let pin = ask(prompt, "P".into(), "").await.unwrap().unwrap();
        assert_eq!(pin.digits(), "1234567890123456");
        assert_eq!(ASK_CAPACITY.with(|c| c.get()), 64);
        // Exactly 64 bytes is read whole (and refused as a PIN), not as "more".
        let prompt = Prompt {
            program: "/bin/printf".into(),
            args: vec!["2".repeat(64)],
        };
        assert_eq!(ask(prompt, "P".into(), "").await.unwrap_err(), PIN_FORMAT);
    }
}
