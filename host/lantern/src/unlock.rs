//! Unlocking a PIN-locked phone from the PC: one "Unlock your <phone>" notification per phone
//! per locked stretch, a KDE password dialog behind its action (one dialog at a time across
//! phones), and the PIN handed to the run loop with its phone's serial, which sends it to that
//! phone's helper as one `unlock{pin}` frame. After the unlock, apps whose open the lock blocked
//! are opened again.
//!
//! The PIN never reaches a log line, an error string, `Debug` output or a process argument: it
//! lives in a [`Pin`] (overwritten when dropped) from the dialog's stdout to the frame.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::process::Stdio;

use anyhow::Result;
use futures_util::StreamExt;
use lantern_proto::{LockReason, SecretPin};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use zbus::Connection;

use crate::daemon::control::View;
use crate::notices::{escape_markup, Notices, Signal};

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

    /// A value read from the Secret Service: exactly 4 to 16 ASCII digits, nothing trimmed.
    /// Anything else is refused with [`PIN_FORMAT`], and `value` is wiped either way.
    pub(crate) fn from_secret(value: Vec<u8>) -> Result<Pin, &'static str> {
        // Wrapped first, so every return path wipes `value`.
        let pin = Pin(ManuallyDrop::new(value));
        if (4..=16).contains(&pin.0.len()) && pin.0.iter().all(u8::is_ascii_digit) {
            Ok(pin)
        } else {
            Err(PIN_FORMAT)
        }
    }

    /// The same digits in a buffer of its own, wiped when that copy drops.
    // Used by the saved-PIN prompt (a later task); until then only by tests.
    #[allow(dead_code)]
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
    /// removed (Decision 14). Ignored by the prompt until the saved-PIN path is built.
    Forget { serial: String },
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
    /// `kdialog --title Lantern --password "<qt>Enter the PIN for {name}</qt>"`: rich text, so
    /// Qt shows the (escaped) name as typed whatever it holds.
    pub fn kdialog() -> Self {
        Self {
            program: "kdialog".into(),
            args: [
                "--title",
                "Lantern",
                "--password",
                "<qt>Enter the PIN for {name}</qt>",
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

/// Runs the PIN dialog: its stdout parsed as a [`Pin`], `Ok(None)` if the user cancelled.
///
/// The dialog is a `kill_on_drop` child read asynchronously: when lanternd stops, [`run`]
/// aborts this future and the dialog is killed, so an unanswered dialog never holds the
/// shutdown (R10). Its stdout is read into a buffer that is wiped whichever way this ends.
async fn ask(prompt: Prompt, name: String) -> Result<Option<Pin>, String> {
    let name = escape_markup(&name);
    let args: Vec<OsString> = prompt
        .args
        .iter()
        .map(|arg| arg.replace("{name}", &name).into())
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
    // Wiped when dropped, on every path (an abort included). The capacity holds any PIN and
    // its newline without a reallocation, so no unwiped copy is left behind.
    let mut out = Pin(ManuallyDrop::new(Vec::with_capacity(64)));
    let read = tokio::io::AsyncReadExt::read_to_end(&mut stdout, &mut out.0).await;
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
}

/// Starts the PIN dialog for phone `serial` (its serial pinned to the answer), if its stretch
/// is open. The caller makes sure no other dialog is open.
fn begin_asking(
    locks: &HashMap<String, PhoneLock>,
    view: &watch::Receiver<View>,
    prompt: &Prompt,
    serial: &str,
    from: &str,
) -> Option<Asking> {
    let Some(lock) = locks.get(serial).filter(|lock| lock.stretch) else {
        tracing::info!(
            serial,
            from,
            "unlock asked for a phone that isn't locked; no PIN dialog"
        );
        return None;
    };
    let name = phone_name(view, serial);
    let prompt = prompt.clone();
    tracing::info!(serial, from, "asking for the PIN");
    Some(Asking {
        task: tokio::spawn(ask(prompt, name)),
        serial: serial.to_owned(),
        stretch: lock.ended,
    })
}

/// A click (notification or tray) for phone `serial`: its dialog opens now, or after the open
/// one is answered (queued at most once; a click for the phone already asked does nothing).
fn want_dialog(
    asking: &mut Option<Asking>,
    queued: &mut VecDeque<String>,
    locks: &HashMap<String, PhoneLock>,
    view: &watch::Receiver<View>,
    prompt: &Prompt,
    serial: &str,
    from: &str,
) {
    match asking {
        Some(open) if open.serial == serial => {
            tracing::debug!(serial, from, "its PIN dialog is already open");
        }
        Some(open) => {
            if !queued.iter().any(|s| s == serial) {
                tracing::info!(
                    serial,
                    from,
                    asking = open.serial,
                    "another PIN dialog is open; this one waits"
                );
                queued.push_back(serial.to_owned());
            }
        }
        None => *asking = begin_asking(locks, view, prompt, serial, from),
    }
}

/// A PIN dialog in flight.
struct Asking {
    task: JoinHandle<Result<Option<Pin>, String>>,
    /// The serial of the phone whose notification was clicked: the PIN goes only to it.
    serial: String,
    /// That phone's `ended` count at the click: an answer after its stretch ended is wiped.
    stretch: u64,
}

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
#[allow(clippy::too_many_arguments)]
pub async fn run(
    conn: Connection,
    mut events: mpsc::Receiver<LockEvent>,
    requests: Requests,
    view: watch::Receiver<View>,
    pins: mpsc::Sender<(String, Pin)>,
    exe: PathBuf,
    prompt: Prompt,
) -> Result<()> {
    let (mut notices, mut actions) = Notices::new(conn).await?;
    let mut locks: HashMap<String, PhoneLock> = HashMap::new();
    // The notification server instance the notice ids in `locks` belong to.
    let mut generation = notices.server_generation();
    let mut asking: Option<Asking> = None;
    // Phones clicked while another phone's dialog was open, in click order.
    let mut queued: VecDeque<String> = VecDeque::new();
    let mut requests = requests.0;
    // Whether `requests` can still deliver (every Request dropped: stop polling it).
    let mut requestable = true;
    loop {
        tokio::select! {
            event = events.recv() => {
                let Some(event) = event else { break };
                match event {
                    LockEvent::Locked { serial, reason } => {
                        let lock = locks.entry(serial.clone()).or_default();
                        if lock.stretch {
                            continue;
                        }
                        tracing::info!(serial, ?reason, "phone locked: asking for its PIN");
                        lock.stretch = true;
                        let name = phone_name(&view, &serial);
                        show(&mut notices, &mut generation, &mut locks, &serial, locked_notice(&name), "Enter PIN…").await;
                    }
                    LockEvent::Result { serial, ok: false, reason } => {
                        tracing::info!(serial, reason = reason.as_deref().unwrap_or(""), "unlock failed");
                        if !locks.get(&serial).is_some_and(|lock| lock.stretch) {
                            // Its stretch already ended (unlocked by hand): nothing to retry.
                            tracing::info!(serial, "the lock stretch already ended; the failure is not shown");
                            continue;
                        }
                        let name = phone_name(&view, &serial);
                        let notice = failed_notice(&name, reason.as_deref());
                        show(&mut notices, &mut generation, &mut locks, &serial, notice, "Try again").await;
                    }
                    LockEvent::Result { serial, ok: true, .. } | LockEvent::Unlocked { serial } => {
                        let lock = locks.entry(serial.clone()).or_default();
                        if lock.stretch || lock.shown != 0 {
                            tracing::info!(serial, "phone unlocked");
                        }
                        lock.stretch = false;
                        lock.ended += 1;
                        notices.close(std::mem::take(&mut lock.shown)).await;
                        // A click queued for it is void: its next stretch asks again.
                        queued.retain(|s| *s != serial);
                    }
                    LockEvent::Reopen { serial, apps } => reopen(&exe, &serial, apps),
                    LockEvent::Forget { .. } => {}
                }
            }
            message = actions.next() => {
                let Some(Ok(message)) = message else { continue };
                // Only the notification server's own signal counts, for a notification of ours.
                let Some(Signal::Action { id, key: action }) = notices.signal(&message) else { continue };
                if id == 0 || action != ACTION {
                    continue;
                }
                let Some(serial) = locks.iter().find(|(_, lock)| lock.shown == id).map(|(s, _)| s.clone()) else {
                    continue;
                };
                want_dialog(&mut asking, &mut queued, &locks, &view, &prompt, &serial, "notification");
            }
            request = requests.recv(), if requestable => {
                let Some(serial) = request else {
                    requestable = false;
                    continue;
                };
                // The tray shows its row only while that phone is locked; a click that raced
                // the unlock opens nothing.
                if !locks.get(&serial).is_some_and(|lock| lock.stretch) {
                    tracing::info!(serial, "unlock requested while that phone isn't locked; no PIN dialog");
                    continue;
                }
                want_dialog(&mut asking, &mut queued, &locks, &view, &prompt, &serial, "tray");
            }
            answer = async { (&mut asking.as_mut().expect("guarded").task).await }, if asking.is_some() => {
                let Asking { serial, stretch: asked_in, .. } = asking.take().expect("guarded");
                let ended = locks.get(&serial).map_or(0, |lock| lock.ended);
                match answer {
                    Ok(Ok(Some(pin))) if asked_in != ended => {
                        drop(pin);
                        tracing::info!(serial, "the lock stretch ended during the PIN dialog; PIN dropped");
                    }
                    Ok(Ok(Some(pin))) => match pins.try_send((serial.clone(), pin)) {
                        Ok(()) => tracing::info!(serial, "PIN handed to the session"),
                        // The Pin inside the error is dropped (wiped) here.
                        Err(_) => tracing::warn!(serial, "PIN not sent: an unlock is already pending"),
                    },
                    Ok(Ok(None)) => {}
                    Ok(Err(message)) => {
                        tracing::warn!(serial, message, "PIN not sent");
                        let name = phone_name(&view, &serial);
                        let notice = (format!("Couldn't unlock {name}"), escape_markup(&message));
                        show(&mut notices, &mut generation, &mut locks, &serial, notice, "Try again").await;
                    }
                    Err(error) => tracing::warn!(%error, "PIN dialog task failed"),
                }
                // The next phone clicked meanwhile (still in the stretch it was clicked in) gets
                // its dialog.
                while asking.is_none() {
                    let Some(next) = queued.pop_front() else { break };
                    asking = begin_asking(&locks, &view, &prompt, &next, "queued");
                }
            }
        }
    }
    // lanternd is stopping: an open PIN dialog is killed (its future dropped: kill_on_drop,
    // the buffer wiped), so it can't hold the shutdown and its answer goes nowhere.
    if let Some(open) = asking.take() {
        tracing::info!(
            serial = open.serial,
            "lanternd is stopping: the PIN dialog is closed"
        );
        open.task.abort();
    }
    // No notice may outlive lanternd (each close is bounded, 5 s).
    for (serial, lock) in locks.iter_mut() {
        if lock.shown != 0 {
            tracing::debug!(serial, id = lock.shown, "closing the unlock notice at exit");
        }
        notices.close(std::mem::take(&mut lock.shown)).await;
    }
    Ok(())
}

/// Runs `exe open --phone serial [--user N] -- pkg` for each app (not waiting for the windows).
fn reopen(exe: &std::path::Path, serial: &str, apps: Vec<(String, u32)>) {
    for (pkg, user) in apps {
        let exe = exe.to_owned();
        let serial = serial.to_owned();
        tokio::spawn(async move {
            let args = reopen_args(&pkg, user, Some(&serial));
            tracing::info!(pkg, user, serial, "reopening after the unlock");
            // desktop::spawn's systemctl lookup blocks: keep it off the async workers.
            let spawned =
                tokio::task::spawn_blocking(move || crate::desktop::spawn(&exe, &args)).await;
            match spawned {
                Ok(Ok(mut child)) => {
                    let _ = child.wait().await;
                }
                Ok(Err(error)) => tracing::warn!(%error, pkg, "could not reopen"),
                Err(error) => tracing::warn!(%error, pkg, "reopen task failed"),
            }
        });
    }
}

/// Starts [`run`] on its own session-bus connection (5 s to connect), with the [`Request`]
/// handle the tray holds. Without a bus there is no unlock prompt: one warning, and `None`.
pub async fn spawn(
    events: mpsc::Receiver<LockEvent>,
    view: watch::Receiver<View>,
    pins: mpsc::Sender<(String, Pin)>,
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
        if let Err(error) = run(conn, events, requests, view, pins, exe, prompt).await {
            tracing::warn!(error = format!("{error:#}"), "unlock prompt stopped");
        }
    });
    Some((task, request))
}

#[cfg(test)]
mod tests {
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
        assert_eq!(Pin::from_secret(b"2468".to_vec()).unwrap().digits(), "2468");
        let sixteen = b"1234567890123456".to_vec();
        assert_eq!(
            Pin::from_secret(sixteen).unwrap().digits(),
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
                Pin::from_secret(bad.to_vec()),
                Err(PIN_FORMAT),
                "case of length {}",
                bad.len()
            );
        }
    }

    #[test]
    fn pin_duplicate_is_a_separate_wiped_buffer() {
        LEAK.with(|leak| leak.set(true));
        let pin = Pin::from_secret(b"2468".to_vec()).unwrap();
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
                "<qt>Enter the PIN for {name}</qt>"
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
        let pin = ask(prompt, "A<B".to_owned()).await.unwrap().unwrap();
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
}
