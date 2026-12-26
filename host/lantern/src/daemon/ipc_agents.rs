//! Agent connections (`lantern mcp` -> lanternd): a client whose first frame is
//! `Control::Agent` sends `agent_call{id, call}` on stream 0 and gets exactly one
//! `agent_reply{id, ok|err}` per call.
//!
//! Every request that waits is a [`Pending`] entry under the hub's own request id (`rid`: one
//! counter for lanternd's run, from 1, never reused). An answer is credited only to the entry
//! with its `rid` ([`Hub::answer`]); a late answer finds no entry and is dropped. Requests
//! answered at once go through [`Hub::reply_now`]. Each entry has a deadline
//! ([`Hub::expire_agents`] answers `timeout`); a session, window or agent connection that ends
//! answers (or, for an agent, drops) every entry waiting on it at once.
//!
//! Nothing here awaits except the `to_helper` send of a `close`; replies are `try_send`, and an
//! agent that cannot keep up is dropped like a slow window. Logs carry ids, ops, serials,
//! packages and counts, never an app label, a reply or a call's text.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex as StdMutex};

use lantern_proto::{
    code, AgentApp, AgentCall, AgentNotif, AgentPhone, AgentWindow, ClipText, KeyAction, LockRead,
    PointerAction, ShotPng, UiText, UiTreeJson, UnlockOutcome, MAX_SHOT_PNG,
};

use crate::unlock::AgentUnlock;

use super::super::agent_input::{self, Gesture, UserActivity};
use super::*;

/// The agents' side of the hub: request ids, waiting requests, spawn requests for the run loop,
/// each live phone's apps and each window's display size.
#[derive(Default)]
pub(super) struct AgentState {
    /// The last `rid` handed out (from 1, never reused in a run).
    pub(super) rid: u64,
    /// Waiting requests by `rid`.
    pub(super) pending: BTreeMap<u64, Pending>,
    /// `(serial, pkg, user)` windows for the run loop to spawn (`lantern open`, no token).
    pub(super) opens: Vec<(String, String, u32)>,
    /// `(serial, pkg, user)` agents' opens the phone's lock blocked, due after its unlock: the
    /// run loop spawns them as agents' opens whether or not an agent still waits (it was told
    /// `locked`, "reopens the app after it").
    pub(super) reopens: Vec<(String, String, u32)>,
    /// The agents' window processes lanternd spawned (the list Lantern's KWin script reads):
    /// a window whose connection's pid is listed when it claims its app is an agent's open.
    pub(super) pids: Option<crate::agent_focus::AgentFocus>,
    /// Agent window -> his window: after the agent's `opened`, lanternd gave the phone's focus
    /// back to his PC-focused window; the agent window's map-time leave (KWin's script handing
    /// the PC focus back) gives it back again (fix 4, group B). Disarmed by that leave, another
    /// window's `focus`, his input in the agent window, or either window's release.
    pub(super) handback: HashMap<u32, u32>,
    /// Agents' windows: the windows whose connection came from a process lanternd spawned for
    /// an agent ([`Self::pids`]), whether or not an agent still waits for them (fix 4 round 1).
    pub(super) spawned: HashSet<u32>,
    /// Each live phone's launcher apps, from its session's catalogue messages.
    pub(super) apps: HashMap<String, Apps>,
    /// Each window's display size, from its `opened` and `resized`.
    pub(super) sizes: HashMap<u32, (u32, u32)>,
    /// Per phone, the releases (pointer cancels, key ups) of stopped actions that its helper
    /// queue had no room for: sent before anything else the hub sends to that phone.
    pub(super) owed: HashMap<String, Owed>,
    /// Types that stopped waiting without the helper's result (timed out, or their agent
    /// left), by `rid`: `(serial, win)`. The helper may still set the text, so its late result
    /// restores his window's focus with no reply (fix 6 round 2, re-review Minor 3). They do not
    /// hold the phone. Gone with their result, their phone's session or their window.
    pub(super) late_types: HashMap<u64, (String, u32)>,
    /// Plan 8b: each live phone's current notifications as its helper forwarded them, oldest
    /// first, at most [`MAX_LISTED`] (Decision 8). Emptied at the session's end, when its
    /// `notif_state` goes from ready to unavailable and when the `notifications` setting reads
    /// off. Never on disk, never logged.
    pub(super) notifs: HashMap<String, Vec<Listed>>,
}

/// Most notifications listed per phone (the companion's own cap); the oldest goes first.
pub const MAX_LISTED: usize = 256;

/// One listed notification (its title and text are [`NotifText`]: never logged).
pub(super) struct Listed {
    pub(super) key: String,
    pub(super) pkg: String,
    pub(super) user: u32,
    pub(super) title: NotifText,
    pub(super) text: NotifText,
    /// When it was posted, in ms since the epoch.
    pub(super) when: u64,
}

/// Releases owed to one phone's helper, oldest first; `warned` once a flush failed.
#[derive(Default)]
pub(super) struct Owed {
    pub(super) frames: std::collections::VecDeque<Frame>,
    pub(super) warned: bool,
}

/// One waiting agent request: its agent (`cid`), the agent's own `id` (echoed in the reply),
/// when it times out, and what it waits for.
pub(super) struct Pending {
    pub(super) cid: u64,
    pub(super) id: u64,
    pub(super) deadline: Instant,
    pub(super) wait: Wait,
}

/// What a [`Pending`] request waits for.
pub(super) enum Wait {
    /// `open_app`: the window of `serial|pkg:user` to get `opened` (`win` once it is known).
    /// `open_notification` (Plan 8b) waits the same way with `notif`, the notification's key:
    /// at the window's first `opened` the helper gets `notif_open{key, win}` if it is still
    /// listed.
    Open {
        serial: String,
        pkg: String,
        user: u32,
        win: Option<u32>,
        notif: Option<String>,
    },
    /// `close_window`: the window's release.
    Close { win: u32 },
    /// `read_tree`: phone `serial`'s helper's `ui_tree_result` for window `win`.
    Tree { serial: String, win: u32 },
    /// `screenshot`: window `win`'s `shot_result`.
    Shot { win: u32 },
    /// `type_text`: phone `serial`'s helper's `ui_type_result` for window `win` (design
    /// amendment 21: the helper sets the field's text through UiAutomation). While it waits it
    /// is the phone's one agent action. His input on that phone marks it `cancelled` but keeps
    /// it (fix 6 round 2): the helper may be setting the text right then, so the agent gets
    /// the helper's real outcome and his window the restore when the result comes.
    Type {
        serial: String,
        win: u32,
        cancelled: bool,
    },
    /// An input action's task ([`act`]) on window `win` of phone `serial`.
    Act {
        serial: String,
        win: u32,
        task: Option<AbortHandle>,
        /// Shared with the task: the hub stops it here (and cancels a pressed pointer).
        gate: Arc<StdMutex<ActGate>>,
        /// The session's helper queue the task sends to (a cancel goes there too).
        helper: mpsc::Sender<Frame>,
    },
    /// `unlock_phone`: phone `serial`'s helper's `lock_state` (a fresh lock read).
    Lock { serial: String },
    /// The unlock prompt's [`AgentUnlock`] for phone `serial` (`clip`: asked for a clipboard
    /// call that found the phone locked, answered as its `locked` error).
    Unlock { serial: String, clip: bool },
    /// `read_clipboard` (`write: false`) or `write_clipboard`: phone `serial`'s helper's
    /// `clip_result`.
    Clip { serial: String, write: bool },
}

/// `too_large` of a clipboard the helper found over [`MAX_CLIP`].
const CLIP_TOO_LARGE: &str = "the phone's clipboard holds more than 1 MiB of text";
/// `clip_unavailable`: any other code the helper sent (its own words are never passed on).
const CLIP_UNAVAILABLE: &str = "the phone's clipboard is unavailable";
/// `stale`: the helper got the write too late and set nothing (P1, as a stale type).
const CLIP_STALE: &str = "the write reached the phone too late and set nothing; try again";
/// `notifs_off`'s message.
const NOTIFS_OFF_MSG: &str = "notifications are off in Lantern settings";
/// `no_notification` for a key the phone's list does not hold.
const NO_NOTIFICATION: &str = "no current notification with that key; list them again";

/// `unlock_unavailable`'s message: the prompt never started, or it is gone.
const NO_PROMPT: &str = "Lantern's unlock prompt is not running";

/// The answer for a request that would wait on a prompt that is not running: the tool
/// `unlock_unavailable`, a clipboard call (`clip`) `locked`.
fn no_prompt(clip: bool) -> AgentError {
    if clip {
        let msg = "phone locked; Lantern's unlock prompt is not running";
        error(code::LOCKED, msg)
    } else {
        error(code::UNLOCK_UNAVAILABLE, NO_PROMPT)
    }
}

/// What an action's task and the hub share. The task sends each frame only while holding the
/// lock and only while not `stopped`, and records where its pointer is down; the hub stops it
/// under the same lock and cancels the pointer at `down`. So once the hub has stopped a task,
/// no frame of it reaches the helper, and its cancel is queued before anything the hub sends
/// next.
///
/// `restore` is his PC-focused window on that phone other than the action's own (Decision 11),
/// kept current by the hub ([`Hub::agents_focus_changed`]) and read by the task when it is
/// about to send the restore; `restored` is the window it sent the restore to.
#[derive(Default)]
pub(super) struct ActGate {
    pub(super) stopped: bool,
    pub(super) down: Option<(f32, f32)>,
    /// The keycode of a key the action has pressed and not released.
    pub(super) key: Option<u32>,
    /// The task has sent its last frame that changes the phone's content (the up, the key up,
    /// the commit): the action happened, whatever follows (only the restore can), and its
    /// `AgentDone` answers it `done` (I-C).
    pub(super) finished: bool,
    /// His input came after `finished`: the restore is dropped, and later PC-focus changes do
    /// not bring it back. His key, `ime` or scroll moves the phone's focus to his window itself
    /// (the hub sends `focus` for it first, S1), and his pointer down moves it on the phone.
    pub(super) restore_dropped: bool,
    pub(super) restore: Option<u32>,
    /// The window the task sent the restore to, and when.
    pub(super) restored: Option<(u32, Instant)>,
}

/// One frame of an action, `after` its start; `down` is how it moves the pointer
/// (`Some(Some(at))` pressed at `at`, `Some(None)` released, `None` unchanged). A `frame` of
/// `None` is the restore: a `focus` for the gate's `restore` window at that time, if any.
pub(super) struct ActStep {
    after: Duration,
    frame: Option<Frame>,
    down: Option<Option<(f32, f32)>>,
    /// How it moves a key, as `down` does the pointer.
    key: Option<Option<u32>>,
}

/// What an action's task holds: its frames, that session's helper queue, his activity, the
/// pause, its request id and the hub's event queue (its only way to report).
pub(super) struct ActRun {
    rid: u64,
    serial: String,
    win: u32,
    size: (u32, u32),
    steps: Vec<ActStep>,
    helper: mpsc::Sender<Frame>,
    gate: Arc<StdMutex<ActGate>>,
    user: UserActivity,
    pause: Duration,
    events: mpsc::Sender<ClientEvent>,
}

fn lock_gate(gate: &StdMutex<ActGate>) -> std::sync::MutexGuard<'_, ActGate> {
    gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn input_frame(win: u32, event: InputEvent) -> Frame {
    Frame {
        kind: Kind::Input,
        stream: win,
        payload: event.encode(),
    }
}

/// How an input event moves the agent's pointer.
fn pointer_effect(event: &InputEvent) -> Option<Option<(f32, f32)>> {
    match *event {
        InputEvent::Pointer { action, x, y, .. } => match action {
            PointerAction::Down | PointerAction::Move => Some(Some((x, y))),
            PointerAction::Up | PointerAction::Cancel => Some(None),
            PointerAction::HoverMove => None,
        },
        _ => None,
    }
}

/// How an input event moves the agent's key.
fn key_effect(event: &InputEvent) -> Option<Option<u32>> {
    match *event {
        InputEvent::Key {
            action, keycode, ..
        } => Some((action == KeyAction::Down).then_some(keycode)),
        _ => None,
    }
}

/// The release of what a stopped action holds pressed on window `win` (taken from the gate):
/// the pointer's `Cancel` (id 1, where it is down) or the pressed key's up. An action presses
/// one pointer or one key, never both.
fn take_release(win: u32, gate: &mut ActGate) -> Option<Frame> {
    if let Some(at) = gate.down.take() {
        return Some(input_frame(win, agent_input::cancel(at)));
    }
    gate.key.take().map(|keycode| {
        let up = InputEvent::Key {
            action: KeyAction::Up,
            keycode,
            meta: 0,
            repeat: 0,
        };
        input_frame(win, up)
    })
}

/// `user_active` with the time left (Decision 8).
fn user_active(pause: Duration, left: Duration) -> AgentError {
    let msg = format!(
        "user is using this phone; agent actions wait until {} after the last input",
        span(pause)
    );
    AgentError {
        retry_ms: Some((left.as_millis() as u64).max(1)),
        ..error(code::USER_ACTIVE, msg)
    }
}

/// One agent action: its frames at their times to that session's helper, then
/// `ClientEvent::AgentDone`. Before each frame after the first it checks his activity (the
/// hub's stop on his input is the first line); every frame goes out under the [`ActGate`].
pub(super) async fn act(run: ActRun) {
    let rid = run.rid;
    let events = run.events.clone();
    if let Some(outcome) = run_steps(run).await {
        let _ = events.send(ClientEvent::AgentDone { rid, outcome }).await;
    }
}

/// The frames of `run`; `None` when the hub stopped it (the hub answers then).
async fn run_steps(run: ActRun) -> Option<Result<AgentResult, AgentError>> {
    let start = Instant::now();
    // The restore is never the step that decides `finished`: the last real frame is.
    let last = run.steps.iter().rposition(|s| s.frame.is_some());
    for (i, step) in run.steps.into_iter().enumerate() {
        tokio::time::sleep_until(start + step.after).await;
        let Ok(permit) = run.helper.reserve().await else {
            let msg = format!("phone {}'s session ended", run.serial);
            return Some(Err(error(code::SESSION_ENDED, msg)));
        };
        let mut gate = lock_gate(&run.gate);
        if gate.stopped {
            return None;
        }
        // A finished action has nothing left to stop: its restore is dropped by his input.
        if i > 0 && !gate.finished {
            if let Some(left) = run.user.busy(&run.serial, Instant::now(), run.pause) {
                gate.stopped = true;
                if let Some(release) = take_release(run.win, &mut gate) {
                    permit.send(release);
                }
                return Some(Err(user_active(run.pause, left)));
            }
        }
        match step.frame {
            Some(frame) => permit.send(frame),
            None => match gate
                .restore
                .filter(|back| *back != run.win && !gate.restore_dropped)
            {
                Some(back) => {
                    let focus = Control::Focus {
                        activation_token: None,
                    };
                    permit.send(control(back, focus));
                    gate.restored = Some((back, Instant::now()));
                }
                None => drop(permit),
            },
        }
        if let Some(down) = step.down {
            gate.down = down;
        }
        if let Some(key) = step.key {
            gate.key = key;
        }
        if Some(i) == last {
            gate.finished = true;
        }
        drop(gate);
    }
    let (w, h) = run.size;
    Some(Ok(AgentResult::Done { win: run.win, w, h }))
}

/// One phone's apps as its session's catalogue messages left them. A full sync (`apps_end`
/// whose count matches the messages since the last one) drops the apps of every user that sent
/// at least one `app` in it but not that app, as `Catalog::end_sync` does: a paused or locked
/// work profile is absent from a full sync, and its apps stay.
#[derive(Default)]
pub(super) struct Apps {
    /// (pkg, user) -> (label, work).
    pub(super) entries: BTreeMap<(String, u32), (String, bool)>,
    /// (pkg, user) of the `app` messages since the last `apps_end`.
    pub(super) seen: BTreeSet<(String, u32)>,
    /// `app` and `app_removed` messages since the last `apps_end` (as `Catalog`'s window
    /// counts them).
    pub(super) count: u32,
    /// A full sync has ended since the session came up.
    pub(super) synced: bool,
}

/// `retry_ms` of a `stale` type (it was over 1 s past its receipt on the phone; nothing was
/// set): try again soon.
const STALE_RETRY_MS: u64 = 500;

/// Why an open spawned by the run loop cannot happen.
pub(super) const NO_OPENER: &str = "Lantern can't open windows here";
/// `open_app` failed while the phone's PIN lock was in the way.
pub(super) const OPEN_LOCKED: &str =
    "phone locked; Lantern asked for the unlock and reopens the app after it";

/// The op's name for logs.
fn op_name(call: &AgentCall) -> &'static str {
    match call {
        AgentCall::ListPhones => "list_phones",
        AgentCall::Connect { .. } => "connect",
        AgentCall::Disconnect { .. } => "disconnect",
        AgentCall::ListApps { .. } => "list_apps",
        AgentCall::OpenApp { .. } => "open_app",
        AgentCall::CloseWindow { .. } => "close_window",
        AgentCall::ListWindows { .. } => "list_windows",
        AgentCall::ReadTree { .. } => "read_tree",
        AgentCall::Screenshot { .. } => "screenshot",
        AgentCall::Tap { .. } => "tap",
        AgentCall::LongPress { .. } => "long_press",
        AgentCall::Swipe { .. } => "swipe",
        AgentCall::Scroll { .. } => "scroll",
        AgentCall::Key { .. } => "key",
        AgentCall::Type { .. } => "type",
        AgentCall::Unlock { .. } => "unlock",
        AgentCall::ReadClip { .. } => "read_clip",
        AgentCall::WriteClip { .. } => "write_clip",
        AgentCall::ListNotifs { .. } => "list_notifs",
        AgentCall::OpenNotif { .. } => "open_notif",
    }
}

/// The window a call names, if any.
fn call_win(call: &AgentCall) -> Option<u32> {
    match call {
        AgentCall::CloseWindow { win }
        | AgentCall::ReadTree { win }
        | AgentCall::Screenshot { win }
        | AgentCall::Tap { win, .. }
        | AgentCall::LongPress { win, .. }
        | AgentCall::Swipe { win, .. }
        | AgentCall::Scroll { win, .. }
        | AgentCall::Key { win, .. }
        | AgentCall::Type { win, .. } => Some(*win),
        _ => None,
    }
}

/// The phone a call names, if any.
fn call_serial(call: &AgentCall) -> Option<&str> {
    match call {
        AgentCall::Connect { serial }
        | AgentCall::Disconnect { serial }
        | AgentCall::ListApps { serial }
        | AgentCall::OpenApp { serial, .. }
        | AgentCall::Unlock { serial }
        | AgentCall::ReadClip { serial }
        | AgentCall::WriteClip { serial, .. }
        | AgentCall::ListNotifs { serial }
        | AgentCall::OpenNotif { serial, .. } => Some(serial),
        AgentCall::ListWindows { serial } => serial.as_deref(),
        _ => None,
    }
}

/// `serial` as it may be logged: an agent can send anything there.
fn loggable(serial: &str) -> &str {
    let ok = serial.len() <= 64
        && serial
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b));
    if ok {
        serial
    } else {
        "?"
    }
}

/// `d` for people: whole seconds as "20 s", else milliseconds.
fn span(d: Duration) -> String {
    if d.subsec_millis() == 0 {
        format!("{} s", d.as_secs())
    } else {
        format!("{} ms", d.as_millis())
    }
}

fn error(code: &str, msg: impl Into<String>) -> AgentError {
    AgentError::new(code, msg)
}

/// `ui_unavailable` for a node list Lantern can't use (the reason quotes nothing of it).
fn unusable_tree(why: lantern_proto::UiTreeError) -> AgentError {
    let msg = format!("the phone sent a tree Lantern can't use ({why})");
    error(code::UI_UNAVAILABLE, msg)
}

/// A checked action: its phone, window, the window's size, that session's helper queue, its
/// frames and whether it moves the phone's focus to the window.
pub(super) struct Planned {
    serial: String,
    win: u32,
    size: (u32, u32),
    helper: mpsc::Sender<Frame>,
    steps: Vec<ActStep>,
    moves_focus: bool,
}

impl Hub {
    /// The agent limits (tests pass smaller ones).
    pub fn set_agent_limits(&mut self, limits: AgentLimits) {
        self.agent_limits = limits;
    }

    /// The agents' window pids (lanternd's [`crate::agent_focus::AgentFocus`] listing): a
    /// window is an agent's open when its connection's pid is listed as it claims its app.
    /// Without it, every window is his.
    pub fn set_agent_pids(&mut self, pids: crate::agent_focus::AgentFocus) {
        self.agents.pids = Some(pids);
    }

    /// Whether process `pid` is an agent's `lantern open` lanternd spawned (and still runs).
    pub(super) fn agents_pid(&self, pid: Option<u32>) -> bool {
        match (pid, &self.agents.pids) {
            (Some(pid), Some(pids)) => pids.listed(pid),
            _ => false,
        }
    }

    /// The earliest deadline of a waiting agent request.
    pub fn agent_deadline(&self) -> Option<Instant> {
        self.agents.pending.values().map(|p| p.deadline).min()
    }

    /// Answers every waiting agent request past its deadline with `timeout` (once: the entry
    /// goes).
    pub fn expire_agents(&mut self) {
        let now = Instant::now();
        let due: Vec<u64> = self
            .agents
            .pending
            .iter()
            .filter(|(_, p)| p.deadline <= now)
            .map(|(rid, _)| *rid)
            .collect();
        for rid in due {
            let Some(wait) = self.agents.pending.get(&rid).map(|p| &p.wait) else {
                continue;
            };
            let l = self.agent_limits;
            let msg = match wait {
                Wait::Open { .. } => format!("the window did not open within {}", span(l.open)),
                Wait::Close { .. } => format!("the window did not close within {}", span(l.close)),
                Wait::Tree { .. } => {
                    format!("the phone did not read the tree within {}", span(l.tree))
                }
                Wait::Shot { .. } => {
                    format!(
                        "the window did not take the screenshot within {}",
                        span(l.shot)
                    )
                }
                Wait::Type { .. } => {
                    format!("the phone did not set the text within {}", span(l.tree))
                }
                Wait::Act { .. } => "the action did not finish in time".to_owned(),
                Wait::Lock { .. } => "the phone did not answer the lock read".to_owned(),
                Wait::Unlock { .. } => {
                    format!("the unlock did not finish within {}", span(l.unlock))
                }
                Wait::Clip { .. } => "the phone did not answer the clipboard request".to_owned(),
            };
            tracing::info!(rid, "agent request timed out");
            if let Wait::Type { serial, win, .. } = wait {
                // The helper may still set it: its late result still restores his focus.
                self.agents.late_types.insert(rid, (serial.clone(), *win));
            }
            // A pressed pointer or key is released: nothing stays down on the phone.
            self.stop_act(rid);
            self.answer(rid, Err(error(code::TIMEOUT, msg)));
        }
    }

    /// The windows to spawn for agents' `open_app` since the last call, `(serial, pkg, user)`:
    /// the run loop opens each with no activation token. Only those still waited for, and the
    /// agents' opens the lock blocked whose phone has been unlocked since (each app once, and
    /// none whose app has an opened window on that phone by now: it is reused, as `open_app`
    /// reuses one, with nothing sent to it; the blocked window itself never opened).
    pub fn take_agent_opens(&mut self) -> Vec<(String, String, u32)> {
        let opens = std::mem::take(&mut self.agents.opens);
        let mut opens: Vec<(String, String, u32)> = opens
            .into_iter()
            .filter(|(serial, pkg, user)| self.spawn_pending(serial, pkg, *user))
            .collect();
        // Fix 4 (N0): an agent's open the lock blocked comes back as an agent's, once.
        for reopen in std::mem::take(&mut self.agents.reopens) {
            let (serial, pkg, user) = &reopen;
            let open = self.open_window_of(serial, pkg, *user);
            if let Some(win) = open.filter(|win| self.opened.contains(win)) {
                tracing::info!(
                    win,
                    serial,
                    pkg,
                    user,
                    "agent's reopen after the unlock: reusing the window"
                );
            } else if !opens.contains(&reopen) {
                opens.push(reopen);
            }
        }
        opens
    }

    /// The window of `serial|pkg:user`, if one is open (or opening).
    fn open_window_of(&self, serial: &str, pkg: &str, user: u32) -> Option<u32> {
        self.info
            .values()
            .find(|w| w.phone.as_deref() == Some(serial) && w.pkg == pkg && w.user == user)
            .map(|w| w.id)
    }

    /// The run loop has no opener: the agents waiting for these spawns get `open_failed`.
    pub fn fail_agent_opens(&mut self, opens: Vec<(String, String, u32)>) {
        for (serial, pkg, user) in opens {
            let rids: Vec<u64> = self
                .agents
                .pending
                .iter()
                .filter(|(_, e)| {
                    matches!(&e.wait, Wait::Open { serial: s, pkg: p, user: u, win: None, notif: _ }
                        if *s == serial && *p == pkg && *u == user)
                })
                .map(|(rid, _)| *rid)
                .collect();
            for rid in rids {
                self.answer(rid, Err(error(code::OPEN_FAILED, NO_OPENER)));
            }
        }
    }

    /// Whether an agent waits for a spawn of `serial|pkg:user` that has no window yet.
    fn spawn_pending(&self, serial: &str, pkg: &str, user: u32) -> bool {
        self.agents.pending.values().any(|e| {
            matches!(&e.wait, Wait::Open { serial: s, pkg: p, user: u, win: None, notif: _ }
                if s == serial && p == pkg && *u == user)
        })
    }

    /// The next request id (from 1, never reused in this run).
    pub(super) fn next_rid(&mut self) -> u64 {
        self.agents.rid = self
            .agents
            .rid
            .checked_add(1)
            .expect("request id space exhausted");
        self.agents.rid
    }

    /// Records agent `cid`'s request `id` as waiting for `wait` until `limit` from now.
    pub(super) fn wait_for(&mut self, cid: u64, id: u64, limit: Duration, wait: Wait) -> u64 {
        let rid = self.next_rid();
        self.agents.pending.insert(
            rid,
            Pending {
                cid,
                id,
                deadline: Instant::now() + limit,
                wait,
            },
        );
        rid
    }

    /// The one answer of waiting request `rid`: its entry goes and its agent gets the reply. A
    /// `rid` no longer waiting (answered, timed out, its agent gone) is dropped.
    pub(super) fn answer(&mut self, rid: u64, reply: Result<AgentResult, AgentError>) {
        let Some(pending) = self.agents.pending.remove(&rid) else {
            tracing::debug!(rid, "answer for no waiting agent request; dropped");
            return;
        };
        // An action answered for any reason sends nothing more (a window or session end
        // needs no cancel; his input, the deadline and a gone agent cancelled it already).
        if let Wait::Act { gate, task, .. } = &pending.wait {
            lock_gate(gate).stopped = true;
            if let Some(task) = task {
                task.abort();
            }
        }
        self.reply_now(pending.cid, pending.id, reply);
    }

    /// Sends agent `cid` the reply to its request `id` without waiting. An agent that is gone
    /// is skipped; one whose queue is full is dropped.
    pub(super) fn reply_now(&mut self, cid: u64, id: u64, reply: Result<AgentResult, AgentError>) {
        tracing::debug!(
            cid,
            id,
            ok = reply.is_ok(),
            code = reply.as_ref().err().map_or("", |e| e.code.as_str()),
            "agent reply"
        );
        let Some(client) = self
            .clients
            .get(&cid)
            .filter(|c| c.kind == ClientKind::Agent)
        else {
            return;
        };
        let (ok, err) = match reply {
            Ok(ok) => (Some(ok), None),
            Err(err) => (None, Some(err)),
        };
        match client
            .out
            .try_send(control(0, Control::AgentReply { id, ok, err }))
        {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                tracing::warn!(cid, "agent queue overflowed; dropping it");
                self.drop_agent(cid);
            }
            Err(TrySendError::Closed(_)) => self.drop_agent(cid),
        }
    }

    /// Agent `cid` is gone (or dropped): its connection closes now and its waiting requests go
    /// without an answer; their late answers find no entry.
    pub(super) fn drop_agent(&mut self, cid: u64) {
        if self.clients.get(&cid).map(|c| c.kind) != Some(ClientKind::Agent) {
            return;
        }
        let Some(client) = self.clients.remove(&cid) else {
            return;
        };
        client.kill();
        // Its running actions stop, a pressed pointer cancelled.
        let acts: Vec<u64> = self
            .agents
            .pending
            .iter()
            .filter(|(_, p)| p.cid == cid && matches!(p.wait, Wait::Act { .. }))
            .map(|(rid, _)| *rid)
            .collect();
        for rid in acts {
            self.stop_act(rid);
        }
        // Its types the helper may still set: their late results still restore his focus.
        for (rid, p) in &self.agents.pending {
            if let Wait::Type { serial, win, .. } = &p.wait {
                if p.cid == cid {
                    self.agents.late_types.insert(*rid, (serial.clone(), *win));
                }
            }
        }
        let before = self.agents.pending.len();
        self.agents.pending.retain(|_, p| p.cid != cid);
        let dropped = before - self.agents.pending.len();
        tracing::info!(cid, dropped, "agent gone");
    }

    /// Client `cid`'s first frame was `agent`: it becomes an agent connection while fewer than
    /// `max_agents` are open, else it is refused and closed.
    pub(super) fn agent_hello(&mut self, cid: u64) {
        let agents = self
            .clients
            .values()
            .filter(|c| c.kind == ClientKind::Agent)
            .count();
        if agents >= self.agent_limits.max_agents {
            tracing::warn!(cid, agents, "too many agent connections; refusing one");
            let msg = Control::error("too many agent connections");
            self.reply_and_finish(cid, control(0, msg));
            return;
        }
        if let Some(client) = self.clients.get_mut(&cid) {
            client.kind = ClientKind::Agent;
            tracing::info!(cid, agents = agents + 1, "agent connected");
        }
    }

    /// One frame from agent `cid`: it must be an `agent_call` on stream 0 (anything else drops
    /// the agent). The frame is never logged or formatted: only its kind, stream and size.
    pub(super) async fn on_agent(&mut self, cid: u64, frame: Frame) -> Result<(), HelperWedged> {
        let decoded = (frame.kind == Kind::Control && frame.stream == 0)
            .then(|| Control::decode(&frame.payload).ok())
            .flatten();
        let Some(Control::AgentCall { id, call }) = decoded else {
            tracing::warn!(
                cid,
                stream = frame.stream,
                kind = ?frame.kind,
                len = frame.payload.len(),
                "agent protocol error; dropping it"
            );
            self.drop_agent(cid);
            return Ok(());
        };
        tracing::info!(
            cid,
            id,
            op = op_name(&call),
            win = call_win(&call).map_or_else(String::new, |w| w.to_string()),
            serial = call_serial(&call).map_or("", loggable),
            "agent call"
        );
        let inflight = self
            .agents
            .pending
            .values()
            .filter(|p| p.cid == cid)
            .count();
        if inflight >= self.agent_limits.max_inflight {
            let msg = format!("{inflight} requests are waiting; wait for one to be answered");
            self.reply_now(cid, id, Err(error(code::TOO_MANY, msg)));
            return Ok(());
        }
        match call {
            AgentCall::ListPhones => {
                let phones = self.agent_phones();
                self.reply_now(cid, id, Ok(AgentResult::Phones { phones }));
            }
            AgentCall::Connect { serial } => {
                self.agent_command(cid, id, DaemonCmd::Connect, serial)
            }
            AgentCall::Disconnect { serial } => match self.paused(&serial) {
                Err(e) => self.reply_now(cid, id, Err(e)),
                Ok(()) => self.agent_command(cid, id, DaemonCmd::Disconnect, serial),
            },
            AgentCall::ListApps { serial } => {
                let reply = self.agent_apps(serial);
                self.reply_now(cid, id, reply);
            }
            AgentCall::ListWindows { serial } => {
                let windows = self.agent_windows(serial.as_deref());
                self.reply_now(cid, id, Ok(AgentResult::Windows { windows }));
            }
            AgentCall::OpenApp { serial, pkg, user } => {
                self.agent_open(cid, id, serial, pkg, user.unwrap_or(0))
            }
            AgentCall::CloseWindow { win } => return self.agent_close(cid, id, win).await,
            AgentCall::ReadTree { win } => return self.agent_read_tree(cid, id, win).await,
            AgentCall::Screenshot { win } => return self.agent_screenshot(cid, id, win).await,
            AgentCall::Type { win, text } => return self.agent_type(cid, id, win, text).await,
            AgentCall::Unlock { serial } => return self.agent_unlock_call(cid, id, serial).await,
            AgentCall::ReadClip { serial } => return self.agent_clip(cid, id, serial, None).await,
            AgentCall::WriteClip { serial, text } => {
                return self.agent_clip(cid, id, serial, Some(text)).await
            }
            AgentCall::ListNotifs { serial } => {
                let reply = self.agent_list_notifs(serial);
                self.reply_now(cid, id, reply);
            }
            AgentCall::OpenNotif { serial, key } => {
                return self.agent_open_notif(cid, id, serial, key).await
            }
            call => return self.agent_act(cid, id, call).await,
        }
        Ok(())
    }

    /// Every phone in the run loop's view, with its lock and its windows.
    fn agent_phones(&self) -> Vec<AgentPhone> {
        self.view
            .phones
            .iter()
            .map(|phone| {
                let mut windows: Vec<u32> = self
                    .windows
                    .iter()
                    .filter(|(_, (_, s))| *s == phone.serial)
                    .map(|(win, _)| *win)
                    .collect();
                windows.sort_unstable();
                AgentPhone {
                    serial: phone.serial.clone(),
                    name: phone.name.clone(),
                    state: phone.state,
                    locked: self.locked(&phone.serial),
                    windows,
                }
            })
            .collect()
    }

    /// `connect_phone`/`disconnect_phone`: queued for the run loop as `daemon{cmd}` is.
    fn agent_command(&mut self, cid: u64, id: u64, cmd: DaemonCmd, serial: String) {
        let reply = match self.daemon_command(cmd, Some(serial)) {
            Ok(command) => {
                tracing::info!(cid, id, ?command, "agent daemon command");
                self.commands.push(command);
                Ok(AgentResult::Queued)
            }
            Err(msg) => Err(error(code::NO_PHONE, msg)),
        };
        self.reply_now(cid, id, reply);
    }

    /// `list_apps`: the live phone's apps by label, then package.
    fn agent_apps(&self, serial: String) -> Result<AgentResult, AgentError> {
        let Some(apps) = self.link(&serial).and(self.agents.apps.get(&serial)) else {
            return Err(error(code::NOT_CONNECTED, NOT_CONNECTED));
        };
        let mut list: Vec<AgentApp> = apps
            .entries
            .iter()
            .map(|((pkg, user), (label, work))| AgentApp {
                pkg: pkg.clone(),
                user: *user,
                label: label.clone(),
                work: *work,
            })
            .collect();
        list.sort_by(|a, b| (&a.label, &a.pkg, a.user).cmp(&(&b.label, &b.pkg, b.user)));
        Ok(AgentResult::Apps {
            serial,
            synced: apps.synced,
            apps: list,
        })
    }

    /// `list_windows`: every window (or only `serial`'s) by id.
    fn agent_windows(&self, serial: Option<&str>) -> Vec<AgentWindow> {
        let mut windows: Vec<AgentWindow> = self
            .info
            .values()
            .filter_map(|info| {
                let on = info.phone.clone()?;
                if serial.is_some_and(|s| s != on) {
                    return None;
                }
                let (w, h) = self.agents.sizes.get(&info.id).copied().unwrap_or((0, 0));
                let label = self
                    .agents
                    .apps
                    .get(&on)
                    .and_then(|apps| apps.entries.get(&(info.pkg.clone(), info.user)))
                    .map(|(label, _)| label.clone());
                Some(AgentWindow {
                    win: info.id,
                    serial: on,
                    pkg: info.pkg.clone(),
                    user: info.user,
                    label,
                    w,
                    h,
                    opened: self.opened.contains(&info.id),
                })
            })
            .collect();
        windows.sort_by_key(|w| w.win);
        windows
    }

    /// `open_app`: reuse the app's window on that phone (nothing is sent to it), else wait for
    /// a spawned one (one spawn per `serial|pkg:user`).
    fn agent_open(&mut self, cid: u64, id: u64, serial: String, pkg: String, user: u32) {
        if self.link(&serial).is_none() {
            let reply = if self.view.phone(&serial).is_some() {
                error(code::NOT_CONNECTED, NOT_CONNECTED)
            } else {
                error(code::NO_PHONE, "no such phone; list phones")
            };
            self.reply_now(cid, id, Err(reply));
            return;
        }
        if let Err(e) = self.paused(&serial) {
            self.reply_now(cid, id, Err(e));
            return;
        }
        if !valid_pkg(&pkg) {
            let msg = "pkg is not an Android package name";
            self.reply_now(cid, id, Err(error(code::BAD_REQUEST, msg)));
            return;
        }
        if !limits::USER.contains(&user) {
            let msg = format!("user must be in 0..={}", limits::USER.end());
            self.reply_now(cid, id, Err(error(code::BAD_REQUEST, msg)));
            return;
        }
        // The catalogue lists launcher apps only: an app it lacks for every user is tried.
        if let Some(apps) = self.agents.apps.get(&serial).filter(|a| a.synced) {
            if !apps.entries.contains_key(&(pkg.clone(), user)) {
                let users: Vec<String> = apps
                    .entries
                    .keys()
                    .filter(|(p, _)| *p == pkg)
                    .map(|(_, u)| u.to_string())
                    .collect();
                if !users.is_empty() {
                    let msg = format!(
                        "{pkg} is on this phone only for Android user(s) {}; pass user",
                        users.join(", ")
                    );
                    self.reply_now(cid, id, Err(error(code::NOT_ON_PHONE, msg)));
                    return;
                }
            }
        }
        let open = self.open_window_of(&serial, &pkg, user);
        let limit = self.agent_limits.open;
        if let Some(win) = open {
            if self.opened.contains(&win) {
                tracing::info!(
                    cid,
                    id,
                    win,
                    serial,
                    pkg,
                    user,
                    "agent open: reusing the window"
                );
                let reply = Ok(AgentResult::Opened { win, reused: true });
                self.reply_now(cid, id, reply);
            } else {
                tracing::info!(
                    cid,
                    id,
                    win,
                    serial,
                    pkg,
                    user,
                    "agent open: waiting for the window"
                );
                let wait = Wait::Open {
                    serial,
                    pkg,
                    user,
                    win: Some(win),
                    notif: None,
                };
                self.wait_for(cid, id, limit, wait);
            }
            return;
        }
        let spawn = !self.spawn_pending(&serial, &pkg, user);
        tracing::info!(
            cid,
            id,
            serial,
            pkg,
            user,
            spawn,
            "agent open: waiting for a new window"
        );
        if spawn {
            self.agents.opens.push((serial.clone(), pkg.clone(), user));
        }
        let wait = Wait::Open {
            serial,
            pkg,
            user,
            win: None,
            notif: None,
        };
        self.wait_for(cid, id, limit, wait);
    }

    /// `close_window`: `close` to the window's phone on its stream (as a window client's
    /// disconnect does); answered `closed` at its release.
    async fn agent_close(&mut self, cid: u64, id: u64, win: u32) -> Result<(), HelperWedged> {
        if !self.windows.contains_key(&win) {
            let msg = format!("no window {win}; list windows");
            self.reply_now(cid, id, Err(error(code::NO_WINDOW, msg)));
            return Ok(());
        }
        let on = self
            .windows
            .get(&win)
            .map(|(_, s)| s.clone())
            .unwrap_or_default();
        if let Err(e) = self.paused(&on) {
            self.reply_now(cid, id, Err(e));
            return Ok(());
        }
        // Nothing to send it to: answered at once rather than at the limit.
        let Some((serial, helper)) = self.window_helper(win) else {
            let msg = format!("window {win}'s phone is not connected");
            self.reply_now(cid, id, Err(error(code::NOT_CONNECTED, msg)));
            return Ok(());
        };
        let limit = self.agent_limits.close;
        self.wait_for(cid, id, limit, Wait::Close { win });
        tracing::info!(cid, id, win, "agent close: closing the window");
        self.flush_owed(&serial).await?;
        to_helper(&serial, &helper, control(win, Control::Close)).await
    }

    /// Window `win` exists and has opened: its phone.
    fn opened_window(&self, win: u32) -> Result<String, AgentError> {
        let Some((_, serial)) = self.windows.get(&win) else {
            return Err(error(
                code::NO_WINDOW,
                format!("no window {win}; list windows"),
            ));
        };
        if !self.opened.contains(&win) || !self.agents.sizes.contains_key(&win) {
            let msg = format!("window {win} has not opened yet");
            return Err(error(code::NOT_OPENED, msg));
        }
        Ok(serial.clone())
    }

    /// `read_tree`: `ui_tree{id: rid, win}` to the window's phone's helper on stream 0;
    /// answered by its `ui_tree_result` with that id ([`Self::agents_tree_result`]).
    async fn agent_read_tree(&mut self, cid: u64, id: u64, win: u32) -> Result<(), HelperWedged> {
        let serial = match self.opened_window(win) {
            Ok(serial) => serial,
            Err(e) => {
                self.reply_now(cid, id, Err(e));
                return Ok(());
            }
        };
        let Some(helper) = self.link(&serial).map(|link| link.helper.clone()) else {
            let msg = format!("phone {serial} is not connected");
            self.reply_now(cid, id, Err(error(code::NOT_CONNECTED, msg)));
            return Ok(());
        };
        let limit = self.agent_limits.tree;
        let wait = Wait::Tree {
            serial: serial.clone(),
            win,
        };
        let rid = self.wait_for(cid, id, limit, wait);
        tracing::info!(
            cid,
            id,
            rid,
            win,
            serial,
            "agent tree read: asking the phone"
        );
        self.flush_owed(&serial).await?;
        to_helper(
            &serial,
            &helper,
            control(0, Control::UiTree { id: rid, win }),
        )
        .await
    }

    /// `unlock_phone` (Plan 8b): a fresh lock read, `lock_query{id: rid}` to the phone's helper
    /// on stream 0, answered by its `lock_state` with that id ([`Self::agents_lock_state`]).
    /// Not paused by his input (Decision 4): it injects nothing. It never makes an attempt of
    /// its own: a locked phone is the unlock prompt's (Plan 7's) to unlock.
    async fn agent_unlock_call(
        &mut self,
        cid: u64,
        id: u64,
        serial: String,
    ) -> Result<(), HelperWedged> {
        let Some(helper) = self.link(&serial).map(|link| link.helper.clone()) else {
            let reply = if self.view.phone(&serial).is_some() {
                error(code::NOT_CONNECTED, NOT_CONNECTED)
            } else {
                error(code::NO_PHONE, "no such phone; list phones")
            };
            self.reply_now(cid, id, Err(reply));
            return Ok(());
        };
        if !self.prompt_running() {
            // A prompt found gone by a refused event: nothing may still wait on it.
            self.unlock_waits_end();
            self.reply_now(cid, id, Err(error(code::UNLOCK_UNAVAILABLE, NO_PROMPT)));
            return Ok(());
        }
        let limit = self.agent_limits.lock;
        let wait = Wait::Lock {
            serial: serial.clone(),
        };
        let rid = self.wait_for(cid, id, limit, wait);
        tracing::info!(serial, rid, "agent unlock asked");
        self.flush_owed(&serial).await?;
        to_helper(&serial, &helper, control(0, Control::LockQuery { id: rid })).await
    }

    /// A `lock_state` from phone `serial`'s helper: credited only to the waiting lock read
    /// with that `id` of that phone; anything else is dropped.
    pub(super) fn agents_lock_state(&mut self, serial: &str, id: u64, state: LockRead) {
        let ours = self
            .agents
            .pending
            .get(&id)
            .is_some_and(|p| matches!(&p.wait, Wait::Lock { serial: s } if s == serial));
        if !ours {
            tracing::debug!(id, serial, "lock state for no waiting read; dropped");
            return;
        }
        match state {
            LockRead::Unlocked => {
                let reply = AgentResult::Unlock {
                    serial: serial.to_owned(),
                    outcome: UnlockOutcome::AlreadyUnlocked,
                    detail: None,
                };
                self.answer(id, Ok(reply));
            }
            LockRead::Unknown => {
                let msg = "the phone's lock state could not be read; try again";
                self.answer(id, Err(error(code::LOCK_UNKNOWN, msg)));
            }
            LockRead::Locked => self.await_unlock(id, serial, false),
        }
    }

    /// Waiting request `rid` found phone `serial` locked: it now waits (up to the `unlock`
    /// limit) for the unlock prompt's answer to `AgentAsk{serial, ask: rid}`. With no prompt,
    /// or one that did not take the ask, it is answered at once: the tool `unlock_unavailable`,
    /// a clipboard call (`clip`) `locked`.
    pub(super) fn await_unlock(&mut self, rid: u64, serial: &str, clip: bool) {
        if !self.agents.pending.contains_key(&rid) {
            return;
        }
        if self.prompt_running() {
            let deadline = Instant::now() + self.agent_limits.unlock;
            if let Some(pending) = self.agents.pending.get_mut(&rid) {
                pending.wait = Wait::Unlock {
                    serial: serial.to_owned(),
                    clip,
                };
                pending.deadline = deadline;
            }
            self.lock_event(LockEvent::AgentAsk {
                serial: serial.to_owned(),
                ask: rid,
            });
            // A refused send only marks the prompt gone: never wait out the limit for it (this
            // ask and any other still waiting on the prompt).
            if !self.prompt_running() {
                self.unlock_waits_end();
            }
            return;
        }
        self.answer(rid, Err(no_prompt(clip)));
    }

    /// The unlock prompt is gone (its task ended: its answers channel closed, or it refused an
    /// event): from now on it counts as not running, and every request waiting on its answer
    /// is answered at once (the tool `unlock_unavailable`, a clipboard call `locked`).
    pub fn unlock_prompt_gone(&mut self) {
        use std::sync::atomic::Ordering;
        if self.lock_events.is_some() && !self.prompt_gone.swap(true, Ordering::Relaxed) {
            tracing::warn!("unlock prompt gone; agents' unlocks are answered unavailable");
        }
        self.unlock_waits_end();
    }

    /// Answers every `Wait::Unlock` at once as with no prompt.
    fn unlock_waits_end(&mut self) {
        let waiting: Vec<(u64, bool)> = self
            .agents
            .pending
            .iter()
            .filter_map(|(rid, p)| match &p.wait {
                Wait::Unlock { clip, .. } => Some((*rid, *clip)),
                _ => None,
            })
            .collect();
        for (rid, clip) in waiting {
            self.answer(rid, Err(no_prompt(clip)));
        }
    }

    /// The unlock prompt's answer: credited only to the waiting `Wait::Unlock` with its `ask`
    /// (the `rid`); anything else (late, duplicate, unknown) is dropped. `detail` is one of
    /// `agent::unlock_detail`'s fixed values.
    pub fn agent_unlock(&mut self, answer: AgentUnlock) {
        let AgentUnlock {
            ask,
            outcome,
            detail,
        } = answer;
        let Some((serial, clip)) = self.agents.pending.get(&ask).and_then(|p| match &p.wait {
            Wait::Unlock { serial, clip } => Some((serial.clone(), *clip)),
            _ => None,
        }) else {
            tracing::debug!(ask, "unlock answer for no waiting request; dropped");
            return;
        };
        tracing::info!(
            rid = ask,
            ?outcome,
            detail = detail.unwrap_or(""),
            "agent unlock answered"
        );
        let reply = if clip {
            let msg = match outcome {
                UnlockOutcome::Unlocked => "phone locked; unlock attempted: unlocked".to_owned(),
                // The prompt's fixed detail as is (never re-mapped: `of` knows only the
                // helper's reasons and would turn `no saved PIN` into `unlock failed`).
                _ => format!(
                    "phone locked; unlock attempted: waiting ({})",
                    detail.unwrap_or("unlock failed")
                ),
            };
            Err(error(code::LOCKED, msg))
        } else {
            Ok(AgentResult::Unlock {
                serial,
                outcome,
                detail: detail.map(str::to_owned),
            })
        };
        self.answer(ask, reply);
    }

    /// `screenshot`: `shot{id: rid}` to the window's client on its stream; answered by its
    /// `shot_result` with that id ([`Self::agents_shot_result`]).
    async fn agent_screenshot(&mut self, cid: u64, id: u64, win: u32) -> Result<(), HelperWedged> {
        if let Err(e) = self.opened_window(win) {
            self.reply_now(cid, id, Err(e));
            return Ok(());
        }
        let Some(&(owner, _)) = self.windows.get(&win) else {
            return Ok(());
        };
        let limit = self.agent_limits.shot;
        let rid = self.wait_for(cid, id, limit, Wait::Shot { win });
        tracing::info!(cid, id, rid, win, "agent screenshot: asking the window");
        // A window that cannot take it is dropped and released: that answers `window_closed`.
        self.send_to_client(owner, control(win, Control::Shot { id: rid }))
            .await
    }

    /// `type_text` (design amendment 21): `ui_type{id: rid, win, text}` to the window's phone's
    /// helper on stream 0, which sets the text of the field with input focus on that window's
    /// display through its UiAutomation connection; answered by its `ui_type_result` with that
    /// id ([`Self::agents_type_result`]). No `focus` or `ime` frame goes before it. Android's
    /// `performAccessibilityAction` moves the phone's focus to the agent's window, so the type
    /// is the phone's one agent action while it waits ([`Self::phone_acting`]), lanternd counts
    /// the phone's focus on that window from the send, and the result is followed by the same
    /// restore of his PC-focused window an action gets (fix 6 round 1). Refused like an action
    /// while he uses the phone (Decision 8), while another action runs, while its lock is in the
    /// way, and for empty or over-limit text. The text is never logged or formatted.
    async fn agent_type(
        &mut self,
        cid: u64,
        id: u64,
        win: u32,
        text: UiText,
    ) -> Result<(), HelperWedged> {
        let serial = match self.opened_window(win) {
            Ok(serial) => serial,
            Err(e) => {
                self.reply_now(cid, id, Err(e));
                return Ok(());
            }
        };
        let Some((helper, locked)) = self
            .link(&serial)
            .map(|link| (link.helper.clone(), link.locked))
        else {
            let msg = format!("phone {serial} is not connected");
            self.reply_now(cid, id, Err(error(code::NOT_CONNECTED, msg)));
            return Ok(());
        };
        if let Err(e) = self.paused(&serial) {
            self.reply_now(cid, id, Err(e));
            return Ok(());
        }
        if locked {
            let msg =
                format!("phone {serial} is locked; agents can't type while its lock is in the way");
            self.reply_now(cid, id, Err(error(code::LOCKED, msg)));
            return Ok(());
        }
        if text.is_empty() {
            // The helper treats an empty `ui_type` text as a protocol error (session over).
            self.reply_now(cid, id, Err(error(code::BAD_REQUEST, "text is empty")));
            return Ok(());
        }
        if text.len() > MAX_IME_TEXT {
            let msg = format!("text is over {MAX_IME_TEXT} bytes");
            self.reply_now(cid, id, Err(error(code::BAD_REQUEST, msg)));
            return Ok(());
        }
        if self.phone_acting(&serial) {
            let msg = format!("phone {serial} is doing another agent action; wait for its answer");
            self.reply_now(cid, id, Err(error(code::BUSY, msg)));
            return Ok(());
        }
        let limit = self.agent_limits.tree;
        let wait = Wait::Type {
            serial: serial.clone(),
            win,
            cancelled: false,
        };
        let rid = self.wait_for(cid, id, limit, wait);
        tracing::info!(cid, id, rid, win, serial, "agent type: asking the phone");
        // The set may move the phone's focus to `win`: his key, `ime` or scroll from his window
        // sends `focus` for it first until the restore (or his own input) moves it back.
        self.focused_on_phone
            .insert(serial.clone(), (win, Instant::now()));
        self.flush_owed(&serial).await?;
        to_helper(
            &serial,
            &helper,
            control(0, Control::UiType { id: rid, win, text }),
        )
        .await
    }

    /// A `ui_type_result` from phone `serial`'s helper: credited only to the waiting
    /// `type_text` with that `id` on that phone and window; `done` (with the window's current
    /// size) when it carries no error, else its code (`ui_unavailable` when it has none; `stale`
    /// with a `retry_ms`). A type his input cancelled gets the same real outcome: a set that
    /// happened is `done`, never `user_active` (fix 6 round 2). Then, whatever the answer, his
    /// PC-focused window on that phone gets the phone's focus back, as after an action: the
    /// set may have moved it, even after his input. The late result of a type that timed out
    /// or whose agent left ([`AgentState::late_types`]) answers no one and only restores, and
    /// not while another agent action runs on the phone (its own restore comes at its end).
    /// Logged by id, serial and code only.
    pub(super) async fn agents_type_result(
        &mut self,
        serial: &str,
        id: u64,
        win: u32,
        failed: Option<(Option<String>, Option<String>)>,
    ) -> Result<(), HelperWedged> {
        let ours = self.agents.pending.get(&id).and_then(|p| match &p.wait {
            Wait::Type {
                serial: s,
                win: w,
                cancelled,
            } if s == serial && *w == win => Some(*cancelled),
            _ => None,
        });
        let Some(cancelled) = ours else {
            let late = self
                .agents
                .late_types
                .get(&id)
                .is_some_and(|(s, w)| s == serial && *w == win);
            if !late {
                tracing::debug!(id, serial, win, "type result for no waiting type; dropped");
                return Ok(());
            }
            self.agents.late_types.remove(&id);
            let back = self
                .restore_target(serial, win)
                .filter(|_| !self.phone_acting(serial));
            tracing::info!(
                id,
                serial,
                win,
                "agent type: late result; nothing to answer"
            );
            return match back {
                Some(back) => {
                    tracing::debug!(
                        win,
                        back,
                        "late type result: phone focus back to his window"
                    );
                    self.focus_back(serial, back).await
                }
                // No restore (another action runs, or no other window of his has the PC
                // focus): the set may have left the phone's focus on `win`, so his next key,
                // `ime` or scroll in his window sends its `focus` first (14). A running action's
                // later restore is newer and wins (`agents_done`). (Fix 7 part C.)
                None => {
                    self.focused_on_phone
                        .insert(serial.to_owned(), (win, Instant::now()));
                    Ok(())
                }
            };
        };
        let reply = match failed {
            None => {
                let (w, h) = self.agents.sizes.get(&win).copied().unwrap_or((0, 0));
                Ok(AgentResult::Done { win, w, h })
            }
            Some((msg, code)) => {
                let code = code.unwrap_or_else(|| code::UI_UNAVAILABLE.to_owned());
                let msg = msg.unwrap_or_else(|| "the phone could not set the text".to_owned());
                let retry_ms = (code == code::STALE).then_some(STALE_RETRY_MS);
                Err(AgentError {
                    retry_ms,
                    ..error(&code, msg)
                })
            }
        };
        tracing::info!(
            id,
            serial,
            win,
            cancelled,
            code = reply.as_ref().err().map_or("", |e| e.code.as_str()),
            "agent type: the phone answered"
        );
        self.answer(id, reply);
        match self.restore_target(serial, win) {
            Some(back) => {
                tracing::debug!(
                    win,
                    back,
                    "agent type answered: phone focus back to his window"
                );
                self.focus_back(serial, back).await
            }
            None => Ok(()),
        }
    }

    /// A `ui_tree_result` from phone `serial`'s helper: credited only to the waiting tree read
    /// with that `id` on that phone and window. Logged by id, serial and sizes only.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn agents_tree_result(
        &mut self,
        serial: &str,
        id: u64,
        win: u32,
        w: u32,
        h: u32,
        nodes: Option<UiTreeJson>,
        truncated: bool,
        failed: Option<(Option<String>, Option<String>)>,
    ) {
        let ours = self.agents.pending.get(&id).is_some_and(
            |p| matches!(&p.wait, Wait::Tree { serial: s, win: w } if s == serial && *w == win),
        );
        if !ours {
            tracing::debug!(id, serial, win, "tree result for no waiting read; dropped");
            return;
        }
        tracing::info!(
            id,
            serial,
            win,
            w,
            h,
            bytes = nodes.as_ref().map_or(0, UiTreeJson::len),
            truncated,
            failed = failed.is_some(),
            "agent tree read: the phone answered"
        );
        let reply = match (failed, nodes) {
            (Some((msg, code)), _) => {
                let code = code.unwrap_or_else(|| code::UI_UNAVAILABLE.to_owned());
                let msg = msg.unwrap_or_else(|| "the phone could not read the tree".to_owned());
                Err(error(&code, msg))
            }
            (None, nodes) => match nodes.as_ref().map(UiTreeJson::parse) {
                Some(Ok(nodes)) => Ok(AgentResult::Tree {
                    win,
                    w,
                    h,
                    nodes,
                    truncated,
                }),
                Some(Err(why)) => Err(unusable_tree(why)),
                None => Err(unusable_tree(lantern_proto::UiTreeError::Malformed)),
            },
        };
        self.answer(id, reply);
    }

    /// A `shot_result` from window `win`'s client on `stream`: credited only to the waiting
    /// screenshot with that `id` of that window on its own stream; anything else is dropped.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn agents_shot_result(
        &mut self,
        cid: u64,
        win: u32,
        stream: u32,
        id: u64,
        (w, h, scale): (u32, u32, u32),
        png: Option<ShotPng>,
        failed: Option<(Option<String>, Option<String>)>,
    ) {
        let ours = stream == win
            && self
                .agents
                .pending
                .get(&id)
                .is_some_and(|p| matches!(p.wait, Wait::Shot { win: w } if w == win));
        if !ours {
            tracing::debug!(
                cid,
                win,
                stream,
                id,
                "shot result for no waiting screenshot; dropped"
            );
            return;
        }
        tracing::info!(
            id,
            win,
            w,
            h,
            scale,
            bytes = png.as_ref().map_or(0, ShotPng::len),
            "agent screenshot: the window answered"
        );
        let reply = match (failed, png) {
            // The window caps its PNG; one over the cap would not fit the agent's reply frame.
            (None, Some(png)) if png.len() > MAX_SHOT_PNG.div_ceil(3) * 4 => Err(error(
                code::TOO_LARGE,
                "the window sent a picture over the limit",
            )),
            (None, Some(png)) => Ok(AgentResult::Shot {
                win,
                w,
                h,
                scale,
                png,
            }),
            (failed, _) => {
                let (msg, code) = failed.unwrap_or((None, None));
                let code = code.unwrap_or_else(|| code::NO_PICTURE.to_owned());
                let msg = msg.unwrap_or_else(|| "the window sent no picture".to_owned());
                Err(error(&code, msg))
            }
        };
        self.answer(id, reply);
    }

    /// Stops running action `rid` (if it is one) through its [`ActGate`]: no frame of it goes
    /// out after this, and what it holds pressed is released (the pointer's `Cancel`, id 1, at
    /// that point, or the key's up) on the action's window stream to the same helper queue,
    /// under the gate's lock; its task is aborted. A release the queue has no room for (or that
    /// would overtake releases already owed to that phone) is owed: [`Self::flush_owed`] sends
    /// it before the hub's next frame to that phone.
    pub(super) fn stop_act(&mut self, rid: u64) {
        let Some(Wait::Act {
            serial,
            win,
            task,
            gate,
            helper,
        }) = self.agents.pending.get(&rid).map(|p| &p.wait)
        else {
            return;
        };
        let (serial, win) = (serial.clone(), *win);
        let owing = self
            .agents
            .owed
            .get(&serial)
            .is_some_and(|o| !o.frames.is_empty());
        let mut owe = None;
        let mut lock = lock_gate(gate);
        lock.stopped = true;
        let release = take_release(win, &mut lock);
        let released = release.is_some();
        if let Some(frame) = release {
            if owing {
                owe = Some(frame);
            } else {
                match helper.try_send(frame) {
                    // Closed: the session is ending and the display with it.
                    Ok(()) | Err(TrySendError::Closed(_)) => {}
                    Err(TrySendError::Full(frame)) => owe = Some(frame),
                }
            }
        }
        drop(lock);
        if let Some(task) = task {
            task.abort();
        }
        tracing::info!(
            rid,
            win,
            released,
            owed = owe.is_some(),
            "agent action stopped"
        );
        if let Some(frame) = owe {
            let owed = self.agents.owed.entry(serial).or_default();
            owed.frames.push_back(frame);
        }
    }

    /// Sends the releases owed to phone `serial`'s helper (oldest first, each through
    /// `to_helper`, bounded) before the hub sends that phone anything else. One that cannot be
    /// sent stays owed (logged once with the count) and the helper is reported wedged.
    pub(super) async fn flush_owed(&mut self, serial: &str) -> Result<(), HelperWedged> {
        let Some(owed) = self.agents.owed.get(serial) else {
            return Ok(());
        };
        let Some(helper) = self.link(serial).map(|link| link.helper.clone()) else {
            self.agents.owed.remove(serial);
            return Ok(());
        };
        let count = owed.frames.len();
        while let Some(frame) = self
            .agents
            .owed
            .get(serial)
            .and_then(|o| o.frames.front().cloned())
        {
            if let Err(wedged) = to_helper(serial, &helper, frame).await {
                if let Some(owed) = self.agents.owed.get_mut(serial) {
                    if !std::mem::replace(&mut owed.warned, true) {
                        let count = owed.frames.len();
                        tracing::warn!(serial, count, "owed agent releases not sent; kept");
                    }
                }
                return Err(wedged);
            }
            if let Some(owed) = self.agents.owed.get_mut(serial) {
                owed.frames.pop_front();
            }
        }
        self.agents.owed.remove(serial);
        tracing::info!(serial, count, "owed agent releases sent");
        Ok(())
    }

    /// While any release is owed: how long the run loop waits before it retries the flush on
    /// its own ([`OWED_RETRY`]); `None` when nothing is owed.
    pub fn owed_retry(&self) -> Option<Duration> {
        self.agents
            .owed
            .values()
            .any(|o| !o.frames.is_empty())
            .then_some(OWED_RETRY)
    }

    /// Flushes every phone's owed releases ([`Self::flush_owed`]). The run loop calls this
    /// after each arm that can owe one (a deadline, an agent gone, any event) and on its retry
    /// timer, so an owed release does not wait for the next frame to that phone. Phones in
    /// `skip` (found wedged earlier in the same turn: their session is ending) are not waited on
    /// a second time; their releases stay owed. Returns the helpers that did not take theirs in
    /// time.
    pub async fn flush_all_owed(&mut self, skip: &[String]) -> Vec<HelperWedged> {
        let serials: Vec<String> = self
            .agents
            .owed
            .keys()
            .filter(|s| !skip.contains(s))
            .cloned()
            .collect();
        let mut wedged = Vec::new();
        for serial in serials {
            if let Err(w) = self.flush_owed(&serial).await {
                wedged.push(w);
            }
        }
        wedged
    }

    /// His input on phone `serial` (before his frame is forwarded): every running action of
    /// that phone that has not finished stops, what it holds pressed released (or owed), and is
    /// answered `user_active`; a finished one only drops its restore. A type the helper has not
    /// answered yet is marked cancelled and kept (fix 6 round 2): the helper may be setting it
    /// right now (it sets nothing past 1 s from its receipt), so it still holds the phone, and
    /// its result gives the agent the real outcome and his window the restore
    /// ([`Self::agents_type_result`]).
    pub(super) fn agents_his_input(&mut self, serial: &str) {
        for (rid, p) in self.agents.pending.iter_mut() {
            if let Wait::Type {
                serial: s,
                cancelled,
                ..
            } = &mut p.wait
            {
                if s == serial && !*cancelled {
                    tracing::info!(rid, serial, "agent type: his input came first; cancelled");
                    *cancelled = true;
                }
            }
        }
        let acts: Vec<u64> = self
            .agents
            .pending
            .iter()
            .filter(|(_, p)| {
                // A finished action happened: its `AgentDone` answers it `done`.
                matches!(&p.wait, Wait::Act { serial: s, gate, .. }
                    if s == serial && !lock_gate(gate).finished)
            })
            .map(|(rid, _)| *rid)
            .collect();
        let pause = self.agent_limits.user_pause;
        for rid in acts {
            self.stop_act(rid);
            self.answer(rid, Err(user_active(pause, pause)));
        }
        // Finished ones only lose their pending restore; their `AgentDone` answers `done`.
        for p in self.agents.pending.values() {
            if let Wait::Act {
                serial: s, gate, ..
            } = &p.wait
            {
                let mut gate = lock_gate(gate);
                if s == serial && gate.finished {
                    gate.restore = None;
                    gate.restore_dropped = true;
                }
            }
        }
    }

    /// The PC focus changed (his `focus`, `blur`, or the focused window's release): every
    /// running action's restore target becomes his PC-focused window if it is another window of
    /// that action's phone, else none (I-A: the window focused when the action ends).
    pub(super) fn agents_focus_changed(&self) {
        for p in self.agents.pending.values() {
            if let Wait::Act {
                serial, win, gate, ..
            } = &p.wait
            {
                let mut gate = lock_gate(gate);
                if !gate.restore_dropped {
                    gate.restore = self.restore_target(serial, *win);
                }
            }
        }
    }

    /// The window that has phone `serial`'s focus as far as lanternd moved it: the newer of
    /// `focused_on_phone` and a restore an action's task has sent whose `AgentDone` the hub has
    /// not handled yet; `None` when lanternd has moved nothing on that phone.
    pub(super) fn phone_focus(&self, serial: &str) -> Option<u32> {
        let mut latest = self.focused_on_phone.get(serial).copied();
        for p in self.agents.pending.values() {
            if let Wait::Act {
                serial: s, gate, ..
            } = &p.wait
            {
                if let Some((back, at)) = lock_gate(gate).restored.filter(|_| s == serial) {
                    if latest.is_none_or(|(_, on_at)| at >= on_at) {
                        latest = Some((back, at));
                    }
                }
            }
        }
        latest.map(|(on, _)| on)
    }

    /// His PC-focused window, when it is another window than `win` on phone `serial`.
    fn restore_target(&self, serial: &str, win: u32) -> Option<u32> {
        self.focused
            .filter(|b| *b != win)
            .filter(|b| self.windows.get(b).is_some_and(|(_, s)| s == serial))
    }

    /// Action `rid`'s task finished: a restore it sent moved the phone's focus to his window,
    /// and its agent gets the outcome.
    pub(super) fn agents_done(&mut self, rid: u64, outcome: Result<AgentResult, AgentError>) {
        let restored = match self.agents.pending.get(&rid).map(|p| &p.wait) {
            Some(Wait::Act { serial, gate, .. }) => {
                lock_gate(gate).restored.map(|r| (serial.clone(), r))
            }
            _ => None,
        };
        // Unless something of his moved the phone's focus after the restore went out.
        if let Some((serial, (back, at))) = restored {
            let newer = self
                .focused_on_phone
                .get(&serial)
                .is_some_and(|(_, on_at)| *on_at > at);
            if !newer {
                self.focused_on_phone.insert(serial, (back, at));
            }
        }
        // Every action's result carries the window's current size (Decision 4).
        let outcome = match outcome {
            Ok(AgentResult::Done { win, w, h }) => {
                let (w, h) = self.agents.sizes.get(&win).copied().unwrap_or((w, h));
                Ok(AgentResult::Done { win, w, h })
            }
            other => other,
        };
        self.answer(rid, outcome);
    }

    /// Decision 8: an action on phone `serial` waits until `user_pause` after his last input
    /// in any of its windows (reads always run).
    fn paused(&self, serial: &str) -> Result<(), AgentError> {
        let pause = self.agent_limits.user_pause;
        match self.user.busy(serial, Instant::now(), pause) {
            Some(left) => Err(user_active(pause, left)),
            None => Ok(()),
        }
    }

    /// Whether phone `serial` has an agent action running or a type waiting for its result (one
    /// per phone: each can move the phone's one focused display).
    fn phone_acting(&self, serial: &str) -> bool {
        self.agents.pending.values().any(|p| {
            matches!(&p.wait, Wait::Act { serial: s, .. } | Wait::Type { serial: s, .. }
                if s == serial)
        })
    }

    /// An input action (`tap`, `long_press`, `swipe`, `scroll`, `key`): checked, then
    /// run as one task in the hub's [`JoinSet`] that sends only on window `win`'s stream (and a
    /// restore on his window's) to that session's helper queue.
    async fn agent_act(&mut self, cid: u64, id: u64, call: AgentCall) -> Result<(), HelperWedged> {
        match self.plan_act(&call) {
            Ok(planned) => {
                // Releases owed to the phone go before the action's first frame.
                if let Err(wedged) = self.flush_owed(&planned.serial).await {
                    let msg = format!("phone {}'s helper is not reading", planned.serial);
                    self.reply_now(cid, id, Err(error(code::BUSY, msg)));
                    return Err(wedged);
                }
                self.start_act(cid, id, planned);
            }
            Err(e) => self.reply_now(cid, id, Err(e)),
        }
        Ok(())
    }

    fn start_act(&mut self, cid: u64, id: u64, planned: Planned) {
        let Planned {
            serial,
            win,
            size,
            helper,
            mut steps,
            moves_focus,
        } = planned;
        let l = self.agent_limits;
        let now = Instant::now();
        // His PC-focused window on this phone (as it is when the action ends: the hub keeps
        // the gate's target current) gets the phone's focus back afterwards.
        let restore = self.restore_target(&serial, win);
        let last = steps.last().map_or(Duration::ZERO, |s| s.after);
        steps.push(ActStep {
            after: last,
            frame: None,
            down: None,
            key: None,
        });
        let limit = l.act_deadline.unwrap_or(last + ACT_MARGIN);
        if moves_focus {
            self.focused_on_phone.insert(serial.clone(), (win, now));
        }
        let gate = Arc::new(StdMutex::new(ActGate {
            restore,
            ..ActGate::default()
        }));
        let wait = Wait::Act {
            serial: serial.clone(),
            win,
            task: None,
            gate: gate.clone(),
            helper: helper.clone(),
        };
        let rid = self.wait_for(cid, id, limit, wait);
        tracing::info!(
            cid,
            id,
            rid,
            win,
            serial,
            frames = steps.len(),
            restore = restore.map_or_else(String::new, |b| b.to_string()),
            "agent action started"
        );
        let run = ActRun {
            rid,
            serial,
            win,
            size,
            steps,
            helper,
            gate,
            user: self.user.clone(),
            pause: l.user_pause,
            events: self.events_tx.clone(),
        };
        // Finished tasks are reaped here; the set (and every task) goes with the hub.
        while self.acts.try_join_next().is_some() {}
        let task = self.acts.spawn(act(run));
        if let Some(Pending {
            wait: Wait::Act { task: slot, .. },
            ..
        }) = self.agents.pending.get_mut(&rid)
        {
            *slot = Some(task);
        }
    }
    /// Checks input action `call` and builds its frames (Decision 8's pause first, then the
    /// snapshot size, one action per phone, the point, the gesture, the key).
    fn plan_act(&self, call: &AgentCall) -> Result<Planned, AgentError> {
        let Some(win) = call_win(call) else {
            return Err(error(code::BAD_REQUEST, "not an action"));
        };
        let serial = self.opened_window(win)?;
        let Some(link) = self.link(&serial) else {
            let msg = format!("phone {serial} is not connected");
            return Err(error(code::NOT_CONNECTED, msg));
        };
        let size = self.agents.sizes.get(&win).copied().unwrap_or((0, 0));
        self.paused(&serial)?;
        let snapshot = match call {
            AgentCall::Tap { size, .. }
            | AgentCall::LongPress { size, .. }
            | AgentCall::Swipe { size, .. }
            | AgentCall::Scroll { size, .. } => *size,
            _ => None,
        };
        if snapshot.is_some_and(|[w, h]| (w, h) != size) {
            let msg = "the window was resized since the tree was read; read it again";
            return Err(error(code::STALE_TREE, msg));
        }
        if self.phone_acting(&serial) {
            let msg = format!("phone {serial} is doing another agent action; wait for its answer");
            return Err(error(code::BUSY, msg));
        }
        let mut planned = Planned {
            serial,
            win,
            size,
            helper: link.helper.clone(),
            steps: Vec::new(),
            moves_focus: false,
        };
        let (gesture, at) = match *call {
            AgentCall::Tap { x, y, .. } => (Gesture::Tap, (x, y)),
            AgentCall::LongPress { x, y, ms, .. } => (Gesture::LongPress { ms }, (x, y)),
            AgentCall::Swipe {
                x1, y1, x2, y2, ms, ..
            } => (Gesture::Swipe { to: (x2, y2), ms }, (x1, y1)),
            AgentCall::Scroll { x, y, dx, dy, .. } => (Gesture::Scroll { dx, dy }, (x, y)),
            AgentCall::Key { keycode, .. } => {
                if agent_input::key_refused(keycode) {
                    let msg = format!("{keycode} acts on the whole phone, not the window");
                    return Err(error(code::REFUSED_KEY, msg));
                }
                planned.steps = self.input_steps(win, agent_input::key_steps(keycode));
                return Ok(planned);
            }
            _ => return Err(error(code::BAD_REQUEST, "not an action")),
        };
        let (vw, vh) = agent_input::video_size(size.0, size.1);
        let outside = |what: &str| {
            let msg = format!(
                "{what} is outside window {win}'s captured area ({vw}x{vh} pixels from 0,0)"
            );
            error(code::OUTSIDE, msg)
        };
        if agent_input::to_norm(at.0, at.1, size.0, size.1).is_none() {
            return Err(outside(&format!("({}, {})", at.0, at.1)));
        }
        let steps = agent_input::plan(&gesture, at, size).map_err(|why| {
            if why == agent_input::MS_ERROR {
                error(code::BAD_REQUEST, why)
            } else {
                outside("the end point")
            }
        })?;
        planned.moves_focus = !matches!(gesture, Gesture::Scroll { .. });
        planned.steps = self.input_steps(win, steps);
        Ok(planned)
    }

    fn input_steps(&self, win: u32, steps: Vec<agent_input::Step>) -> Vec<ActStep> {
        steps
            .into_iter()
            .map(|s| ActStep {
                after: s.after,
                frame: Some(input_frame(win, s.event)),
                down: pointer_effect(&s.event),
                key: key_effect(&s.event),
            })
            .collect()
    }

    /// Phone `serial`'s session is ending (before its windows are released): its waiting
    /// requests are answered (`close` as closed, the rest `session_ended`) and its apps go.
    pub(super) fn agents_session_down(&mut self, serial: &str) {
        let on_phone = |win: &u32| self.windows.get(win).is_some_and(|(_, s)| s == serial);
        let mut closed = Vec::new();
        let mut ended = Vec::new();
        for (rid, p) in &self.agents.pending {
            match &p.wait {
                Wait::Close { win } if on_phone(win) => closed.push((*rid, *win)),
                Wait::Shot { win } if on_phone(win) => ended.push(*rid),
                Wait::Open { serial: s, .. }
                | Wait::Tree { serial: s, .. }
                | Wait::Type { serial: s, .. }
                | Wait::Act { serial: s, .. }
                | Wait::Lock { serial: s }
                | Wait::Unlock { serial: s, .. }
                | Wait::Clip { serial: s, .. }
                    if s == serial =>
                {
                    ended.push(*rid)
                }
                _ => {}
            }
        }
        for (rid, win) in closed {
            self.answer(rid, Ok(AgentResult::Closed { win }));
        }
        for rid in ended {
            let msg = format!("phone {serial}'s session ended");
            self.answer(rid, Err(error(code::SESSION_ENDED, msg)));
        }
        self.agents.apps.remove(serial);
        // Its notifications went with the companion's session (Decision 8).
        self.agents.notifs.remove(serial);
        self.agents.late_types.retain(|_, (s, _)| s != serial);
        self.agents.opens.retain(|(s, ..)| s != serial);
        self.agents.reopens.retain(|(s, ..)| s != serial);
        // The helper is gone, and the display with what was pressed on it.
        self.agents.owed.remove(serial);
    }

    /// Window `win` is being released: its size goes; a waiting `close` is answered closed, a
    /// waiting `open`, tree read, screenshot, type or action `window_closed` (an action's task is
    /// stopped by [`Self::answer`]).
    pub(super) fn agents_release(&mut self, win: u32) {
        self.agents.sizes.remove(&win);
        self.agents.spawned.remove(&win);
        self.agents.late_types.retain(|_, (_, w)| *w != win);
        self.agents
            .handback
            .retain(|agent, his| *agent != win && *his != win);
        let mut closed = Vec::new();
        let mut gone = Vec::new();
        for (rid, p) in &self.agents.pending {
            match &p.wait {
                Wait::Close { win: w } if *w == win => closed.push(*rid),
                Wait::Open { win: Some(w), .. }
                | Wait::Shot { win: w }
                | Wait::Tree { win: w, .. }
                | Wait::Type { win: w, .. }
                | Wait::Act { win: w, .. }
                    if *w == win =>
                {
                    gone.push(*rid)
                }
                _ => {}
            }
        }
        for rid in closed {
            self.answer(rid, Ok(AgentResult::Closed { win }));
        }
        for rid in gone {
            let msg = format!("window {win} closed");
            self.answer(rid, Err(error(code::WINDOW_CLOSED, msg)));
        }
    }

    /// New window `win` claimed `serial|pkg:user` (`spawned`: its connection is an agent's
    /// spawn, [`Self::agents_pid`]): every agent waiting for a spawn of that app on that phone
    /// waits for this window, whoever's it is.
    pub(super) fn agents_bind(
        &mut self,
        serial: &str,
        pkg: &str,
        user: u32,
        win: u32,
        spawned: bool,
    ) {
        if spawned {
            self.agents.spawned.insert(win);
        }
        for e in self.agents.pending.values_mut() {
            if let Wait::Open {
                serial: s,
                pkg: p,
                user: u,
                win: w @ None,
                notif: _,
            } = &mut e.wait
            {
                if s == serial && p == pkg && *u == user {
                    *w = Some(win);
                }
            }
        }
    }

    /// Window `win`'s first `opened`: every agent waiting for it gets `opened`, except the
    /// notifications' opens: their requests are returned, still waiting, for
    /// [`Self::agents_notif_opens`] after the `opened` has reached the window (this runs
    /// before, and `to_helper` is async).
    pub(super) fn agents_opened(&mut self, win: u32) -> Vec<u64> {
        let mut notif = Vec::new();
        for rid in self.open_waits(win) {
            let of_notif = self
                .agents
                .pending
                .get(&rid)
                .is_some_and(|p| matches!(p.wait, Wait::Open { notif: Some(_), .. }));
            if of_notif {
                notif.push(rid);
            } else {
                self.answer(rid, Ok(AgentResult::Opened { win, reused: false }));
            }
        }
        notif
    }

    /// The notifications' opens of window `win` on phone `serial` (its first `opened` has
    /// gone to the window, [`Self::agents_opened`]): each key still in the phone's list gets
    /// `notif_open{key, win}` to the helper and its agent `opened{win, reused: false}`; one
    /// that went meanwhile sends nothing and is answered `no_notification`, and one whose phone
    /// he is using now (8a's pause, checked again here) sends nothing and is answered
    /// `user_active` with its `retry_ms`. Nothing goes to the window. A wedged helper leaves
    /// the rest waiting: the session's end answers them.
    pub(super) async fn agents_notif_opens(
        &mut self,
        serial: &str,
        win: u32,
        rids: Vec<u64>,
    ) -> Result<(), HelperWedged> {
        for rid in rids {
            let key = self.agents.pending.get(&rid).and_then(|p| match &p.wait {
                Wait::Open {
                    serial: s,
                    win: Some(w),
                    notif: Some(key),
                    ..
                } if s == serial && *w == win => Some(key.clone()),
                _ => None,
            });
            let Some(key) = key else {
                continue;
            };
            match self.listed(serial, &key) {
                None => {
                    tracing::info!(
                        rid,
                        serial,
                        key,
                        win,
                        "agent notif_open: the notification went before its window opened"
                    );
                    let msg = format!(
                        "the notification was removed before its app opened; window {win} is open"
                    );
                    self.answer(rid, Err(error(code::NO_NOTIFICATION, msg)));
                }
                Some((pkg, user)) => {
                    // An action: his input since the call pauses it as at the call (Decision 8).
                    if let Err(paused) = self.paused(serial) {
                        tracing::info!(
                            rid,
                            serial,
                            key,
                            win,
                            "agent notif_open: he used the phone before its window opened"
                        );
                        self.answer(rid, Err(paused));
                        continue;
                    }
                    self.notif_open(serial, &key, &pkg, user, win).await?;
                    self.answer(rid, Ok(AgentResult::Opened { win, reused: false }));
                }
            }
        }
        Ok(())
    }

    /// `notif_open{key, win}` to phone `serial`'s helper (after its owed releases).
    async fn notif_open(
        &mut self,
        serial: &str,
        key: &str,
        pkg: &str,
        user: u32,
        win: u32,
    ) -> Result<(), HelperWedged> {
        let Some(helper) = self.link(serial).map(|link| link.helper.clone()) else {
            return Ok(());
        };
        tracing::info!(serial, key, pkg, user, win, "agent notif_open");
        self.flush_owed(serial).await?;
        let open = Control::NotifOpen {
            key: key.to_owned(),
            win,
        };
        to_helper(serial, &helper, control(0, open)).await
    }

    /// The error for a phone with no live link: `not_connected` when the run loop knows it.
    fn not_live(&self, serial: &str) -> AgentError {
        if self.view.phone(serial).is_some() {
            error(code::NOT_CONNECTED, NOT_CONNECTED)
        } else {
            error(code::NO_PHONE, "no such phone; list phones")
        }
    }

    /// `read_clipboard` (`text: None`) or `write_clipboard` (Plan 8b): `clip_read{id: rid}` or
    /// `clip_write{id: rid, text}` to the phone's helper on stream 0, answered by its
    /// `clip_result` with that id ([`Self::agents_clip_result`]). A write is an action
    /// (paused by his input, Decision 8); a read is not. Neither touches clipboard sync: no
    /// PC clipboard, no other phone, no echo memory, and both work with sync off. The text is
    /// never logged.
    async fn agent_clip(
        &mut self,
        cid: u64,
        id: u64,
        serial: String,
        text: Option<ClipText>,
    ) -> Result<(), HelperWedged> {
        let Some(helper) = self.link(&serial).map(|link| link.helper.clone()) else {
            let reply = self.not_live(&serial);
            self.reply_now(cid, id, Err(reply));
            return Ok(());
        };
        if let Some(text) = &text {
            let refused = if let Err(e) = self.paused(&serial) {
                Some(e)
            } else if text.is_empty() {
                Some(error(code::BAD_REQUEST, "text is empty"))
            } else if text.len() > MAX_CLIP {
                Some(error(code::TOO_LARGE, "text is over 1 MiB"))
            } else {
                None
            };
            if let Some(e) = refused {
                self.reply_now(cid, id, Err(e));
                return Ok(());
            }
        }
        let write = text.is_some();
        let limit = self.agent_limits.clip;
        let wait = Wait::Clip {
            serial: serial.clone(),
            write,
        };
        let rid = self.wait_for(cid, id, limit, wait);
        tracing::info!(
            cid,
            id,
            rid,
            serial,
            write,
            bytes = text.as_ref().map_or(0, ClipText::len),
            "agent clipboard: asking the phone"
        );
        self.flush_owed(&serial).await?;
        let ask = match text {
            Some(text) => Control::ClipWrite { id: rid, text },
            None => Control::ClipRead { id: rid },
        };
        to_helper(&serial, &helper, control(0, ask)).await
    }

    /// A `clip_result` from phone `serial`'s helper: credited only to the waiting clipboard
    /// call with that `id` of that phone; anything else is dropped. Its `code` is the helper's
    /// free text: `locked` waits for the unlock prompt's answer (Decision 5), `too_large` and a
    /// write's `stale` (P1) get fixed messages, any other `clip_unavailable`; its `error` is
    /// never read. Logged by id, serial, the agent's code and the size only.
    pub(super) fn agents_clip_result(
        &mut self,
        serial: &str,
        id: u64,
        text: Option<ClipText>,
        sensitive: bool,
        failed: Option<String>,
    ) {
        let write = self.agents.pending.get(&id).and_then(|p| match &p.wait {
            Wait::Clip { serial: s, write } if s == serial => Some(*write),
            _ => None,
        });
        let Some(write) = write else {
            tracing::debug!(id, serial, "clip result for no waiting request; dropped");
            return;
        };
        let bytes = text.as_ref().map_or(0, ClipText::len);
        let reply = match failed.as_deref().filter(|c| !c.is_empty()) {
            Some(code::LOCKED) => {
                tracing::info!(id, serial, write, "agent clipboard: the phone is locked");
                self.await_unlock(id, serial, true);
                return;
            }
            Some(code::TOO_LARGE) => Err(error(code::TOO_LARGE, CLIP_TOO_LARGE)),
            Some(code::STALE) if write => Err(AgentError {
                retry_ms: Some(STALE_RETRY_MS),
                ..error(code::STALE, CLIP_STALE)
            }),
            Some(_) => Err(error(code::CLIP_UNAVAILABLE, CLIP_UNAVAILABLE)),
            None if write => Ok(AgentResult::ClipWritten {
                serial: serial.to_owned(),
            }),
            None if bytes > MAX_CLIP => Err(error(code::CLIP_UNAVAILABLE, CLIP_UNAVAILABLE)),
            None => Ok(AgentResult::Clip {
                serial: serial.to_owned(),
                text,
                sensitive,
            }),
        };
        tracing::info!(
            id,
            serial,
            write,
            bytes,
            sensitive,
            code = reply.as_ref().err().map_or("", |e| e.code.as_str()),
            "agent clipboard: the phone answered"
        );
        self.answer(id, reply);
    }

    /// The `notifications` setting (no settings: on). Read off, every phone's list empties
    /// (Decision 8).
    pub(super) fn notifs_on(&mut self) -> bool {
        let on = self
            .settings
            .as_ref()
            .is_none_or(|settings| settings.borrow().notifications);
        if !on && !self.agents.notifs.is_empty() {
            tracing::debug!("notifications off: the agents' lists emptied");
            self.agents.notifs.clear();
        }
        on
    }

    /// A checked `notif` from phone `serial`'s live session, into its list: an entry with that
    /// key is replaced in place, else it goes last and the oldest goes past [`MAX_LISTED`].
    #[allow(clippy::too_many_arguments)]
    pub(super) fn agents_list_notif(
        &mut self,
        serial: &str,
        key: &str,
        pkg: &str,
        user: u32,
        title: NotifText,
        text: NotifText,
        when: u64,
    ) {
        let entry = Listed {
            key: key.to_owned(),
            pkg: pkg.to_owned(),
            user,
            title,
            text,
            when,
        };
        let list = self.agents.notifs.entry(serial.to_owned()).or_default();
        match list.iter_mut().find(|l| l.key == key) {
            Some(slot) => *slot = entry,
            None => {
                list.push(entry);
                if list.len() > MAX_LISTED {
                    list.remove(0);
                }
            }
        }
    }

    /// A valid `notif_removed` from phone `serial`: that notification leaves its list.
    pub(super) fn agents_unlist_notif(&mut self, serial: &str, key: &str) {
        if let Some(list) = self.agents.notifs.get_mut(serial) {
            list.retain(|l| l.key != key);
        }
    }

    /// Phone `serial`'s notifications stopped (its `notif_state` went from ready to
    /// unavailable: the companion's key table is gone): its list empties.
    pub(super) fn agents_notifs_stopped(&mut self, serial: &str) {
        self.agents.notifs.remove(serial);
    }

    /// The listed notification `key` of phone `serial`: its `(pkg, user)`.
    fn listed(&self, serial: &str, key: &str) -> Option<(String, u32)> {
        self.agents
            .notifs
            .get(serial)?
            .iter()
            .find(|l| l.key == key)
            .map(|l| (l.pkg.clone(), l.user))
    }

    /// `notifs_off`, while the setting is off.
    fn notifs_off() -> AgentError {
        error(code::NOTIFS_OFF, NOTIFS_OFF_MSG)
    }

    /// `list_notifications` (Plan 8b): the live phone's list, oldest first, each with its
    /// app's launcher label when the catalogue has it. Not paused by his input (a read).
    fn agent_list_notifs(&mut self, serial: String) -> Result<AgentResult, AgentError> {
        let Some(state) = self.link(&serial).map(|link| link.notif.clone()) else {
            return Err(self.not_live(&serial));
        };
        if !self.notifs_on() {
            return Err(Self::notifs_off());
        }
        if let Some((CompanionState::Unavailable, msg)) = state {
            let msg = self
                .access_note(&serial)
                .map(str::to_owned)
                .or(msg)
                .unwrap_or_else(|| "the phone's notifications are unavailable".to_owned());
            return Err(error(code::NOTIFS_UNAVAILABLE, msg));
        }
        let apps = self.agents.apps.get(&serial);
        let notifs: Vec<AgentNotif> = self
            .agents
            .notifs
            .get(&serial)
            .map(|list| {
                list.iter()
                    .map(|l| AgentNotif {
                        key: l.key.clone(),
                        pkg: l.pkg.clone(),
                        user: l.user,
                        label: apps
                            .and_then(|apps| apps.entries.get(&(l.pkg.clone(), l.user)))
                            .map(|(label, _)| label.clone()),
                        title: l.title.clone(),
                        text: l.text.clone(),
                        when: l.when,
                    })
                    .collect()
            })
            .unwrap_or_default();
        tracing::debug!(serial, n = notifs.len(), "notifications listed");
        Ok(AgentResult::Notifs { serial, notifs })
    }

    /// `open_notification` (Plan 8b): an action (paused by his input). The listed
    /// notification's app window on that phone, if opened, gets nothing (Decision 9: no
    /// `focus`, no token); the helper gets `notif_open{key, win}` and the agent `opened{win,
    /// reused: true}`, then his PC-focused window of that phone gets the phone's focus back as
    /// after an action (P2). Otherwise it waits like `open_app` (one spawn per app, no token)
    /// and the `notif_open` goes at the window's first `opened` ([`Self::agents_notif_opens`]).
    async fn agent_open_notif(
        &mut self,
        cid: u64,
        id: u64,
        serial: String,
        key: String,
    ) -> Result<(), HelperWedged> {
        let refused = if !valid_notif_key(&key) {
            Some(error(code::BAD_REQUEST, "key is not a notification key"))
        } else if self.link(&serial).is_none() {
            Some(self.not_live(&serial))
        } else if !self.notifs_on() {
            Some(Self::notifs_off())
        } else {
            self.paused(&serial).err()
        };
        if let Some(e) = refused {
            self.reply_now(cid, id, Err(e));
            return Ok(());
        }
        let Some((pkg, user)) = self.listed(&serial, &key) else {
            self.reply_now(cid, id, Err(error(code::NO_NOTIFICATION, NO_NOTIFICATION)));
            return Ok(());
        };
        let limit = self.agent_limits.open;
        let open = self.open_window_of(&serial, &pkg, user);
        if let Some(win) = open.filter(|win| self.opened.contains(win)) {
            if let Err(wedged) = self.notif_open(&serial, &key, &pkg, user, win).await {
                let msg = format!("phone {serial}'s helper is not reading");
                self.reply_now(cid, id, Err(error(code::BUSY, msg)));
                return Err(wedged);
            }
            self.reply_now(cid, id, Ok(AgentResult::Opened { win, reused: true }));
            // The open may move the phone's focus to `win`: his PC-focused window of this phone
            // (read now) gets it back at once, as at an action's end, unless an action runs
            // (its own restore does it at its end), as after an agent's open (P2).
            let back = self
                .restore_target(&serial, win)
                .filter(|_| !self.phone_acting(&serial));
            if let Some(back) = back {
                tracing::debug!(
                    win,
                    back,
                    "agent notif_open: phone focus back to his window"
                );
                self.focus_back(&serial, back).await?;
            }
            return Ok(());
        }
        let spawn = open.is_none() && !self.spawn_pending(&serial, &pkg, user);
        tracing::info!(
            cid,
            id,
            serial,
            key,
            pkg,
            user,
            win = open.map_or_else(String::new, |w| w.to_string()),
            spawn,
            "agent notif_open: waiting for the window"
        );
        if spawn {
            self.agents.opens.push((serial.clone(), pkg.clone(), user));
        }
        let wait = Wait::Open {
            serial,
            pkg,
            user,
            win: open,
            notif: Some(key),
        };
        self.wait_for(cid, id, limit, wait);
        Ok(())
    }

    /// Window `win` got an `error` before `opened`: the helper's `msg`, or `None` when the
    /// phone's lock was in the way (the hub asked for the unlock and reopens the app).
    pub(super) fn agents_open_failed(&mut self, win: u32, msg: Option<String>) {
        let reply = match msg {
            Some(msg) => error(code::OPEN_FAILED, msg),
            None => error(code::LOCKED, OPEN_LOCKED),
        };
        for rid in self.open_waits(win) {
            self.answer(rid, Err(reply.clone()));
        }
    }

    /// Fix 4 group B: agent window `win` on phone `serial` reported its first `opened` (Android
    /// focused its display at the launch, before that). When his window of that phone holds the
    /// PC focus, the phone's focus goes back to it, after the launch's own move, and the agent
    /// window's map-time leave is armed to give it back again. Never moves the PC's focus.
    pub(super) async fn agents_focus_back_after_open(
        &mut self,
        serial: &str,
        win: u32,
    ) -> Result<(), HelperWedged> {
        let Some(back) = self.restore_target(serial, win) else {
            return Ok(());
        };
        self.agents.handback.insert(win, back);
        // An action running on the phone (a gesture between its `focus` and its end) is not
        // cut into: its own restore gives his window the phone's focus at its end.
        if self.phone_acting(serial) {
            tracing::debug!(
                win,
                back,
                "agent window opened during an action: no focus-back"
            );
            return Ok(());
        }
        tracing::debug!(
            win,
            back,
            "agent window opened: phone focus back to his window"
        );
        self.focus_back(serial, back).await
    }

    /// Agent window `win` lost the PC focus: when it is the armed map-time leave and it was the
    /// focused window, his window `back` (which KWin's script gave the PC focus back to) is the
    /// focused one again and gets the phone's focus back (at once, or by a running action's
    /// restore). `true` when it did.
    pub(super) async fn agents_hand_back(&mut self, win: u32) -> Result<bool, HelperWedged> {
        let Some(back) = self.agents.handback.remove(&win) else {
            return Ok(false);
        };
        let Some(serial) = self.windows.get(&win).map(|(_, s)| s.clone()) else {
            return Ok(false);
        };
        let his = self.windows.get(&back).is_some_and(|(_, s)| *s == serial);
        if self.focused != Some(win) || !his {
            return Ok(false);
        }
        tracing::debug!(
            win,
            back,
            "agent window handed the focus back: phone focus to his window"
        );
        self.focused = Some(back);
        self.agents_focus_changed();
        // As at the `opened`: a running action's restore does it at the action's end.
        if !self.phone_acting(&serial) {
            self.focus_back(&serial, back).await?;
        }
        Ok(true)
    }

    /// A `focus` from window `win`: an armed hand-back of any other window is over (the PC's
    /// focus moved by itself), unless `win` is that hand-back's own target. His window's enter
    /// is KWin's script handing the PC focus back, and it can reach lanternd before the agent
    /// window's map-time enter and leave do (two connections, fix 5): that leave must still
    /// give the phone's focus back, else the agent window's forwarded enter is the last one.
    pub(super) fn agents_focus_from(&mut self, win: u32) {
        self.agents
            .handback
            .retain(|agent, his| *agent == win || *his == win);
    }

    /// Sends `focus` for window `back` to phone `serial`'s helper (after its owed releases), as
    /// an agent action's restore does; lanternd then counts the phone's focus on `back`.
    async fn focus_back(&mut self, serial: &str, back: u32) -> Result<(), HelperWedged> {
        let Some(helper) = self.link(serial).map(|link| link.helper.clone()) else {
            return Ok(());
        };
        self.flush_owed(serial).await?;
        let focus = Control::Focus {
            activation_token: None,
        };
        to_helper(serial, &helper, control(back, focus)).await?;
        self.focused_on_phone
            .insert(serial.to_owned(), (back, Instant::now()));
        Ok(())
    }

    /// Whether window `win` is an agent's open: its connection came from a process lanternd
    /// spawned for an agent (an `open_app`, or an agent's open reopened after the unlock),
    /// whether or not an agent still waits for it. His window that claims the app while an
    /// agent's spawn of it is in flight is his.
    pub(super) fn agents_window(&self, win: u32) -> bool {
        self.agents.spawned.contains(&win)
    }

    /// The requests waiting for window `win` to open.
    fn open_waits(&self, win: u32) -> Vec<u64> {
        self.agents
            .pending
            .iter()
            .filter(|(_, p)| matches!(p.wait, Wait::Open { win: Some(w), .. } if w == win))
            .map(|(rid, _)| *rid)
            .collect()
    }

    /// A catalogue message from phone `serial`'s helper, into its apps (nothing is logged).
    pub(super) fn agents_catalogue(&mut self, serial: &str, c: &Control) {
        let Some(apps) = self.agents.apps.get_mut(serial) else {
            return;
        };
        match c {
            Control::App {
                pkg,
                user,
                label,
                work,
                ..
            } => {
                apps.count = apps.count.saturating_add(1);
                if valid_pkg(pkg) && limits::USER.contains(user) {
                    let key = (pkg.clone(), *user);
                    apps.entries.insert(key.clone(), (label.clone(), *work));
                    apps.seen.insert(key);
                }
            }
            Control::AppRemoved { pkg, user } => {
                apps.count = apps.count.saturating_add(1);
                apps.entries.remove(&(pkg.clone(), *user));
            }
            Control::AppsEnd { count } => {
                let seen = std::mem::take(&mut apps.seen);
                let got = std::mem::take(&mut apps.count);
                if got != *count {
                    return;
                }
                let users: BTreeSet<u32> = seen.iter().map(|(_, user)| *user).collect();
                apps.entries
                    .retain(|key, _| !users.contains(&key.1) || seen.contains(key));
                apps.synced = true;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An agent client on one end of a socket pair; the other end is returned.
    async fn agent(hub: &mut Hub) -> (u64, UnixStream) {
        let (mut ours, theirs) = UnixStream::pair().unwrap();
        hub.add_client(theirs);
        let cid = hub.next_cid;
        write_frame_async(&mut ours, &control(0, Control::Agent))
            .await
            .unwrap();
        let event = timeout(Duration::from_secs(2), hub.next_event())
            .await
            .unwrap();
        hub.on_client(event).await.unwrap();
        assert_eq!(hub.clients[&cid].kind, ClientKind::Agent);
        (cid, ours)
    }

    /// The next reply on `ours`: (id, code or "ok").
    async fn reply(ours: &mut UnixStream) -> (u64, String) {
        let frame = timeout(Duration::from_secs(2), read_frame_async(ours))
            .await
            .expect("no reply")
            .unwrap()
            .unwrap();
        match Control::decode(&frame.payload).unwrap() {
            Control::AgentReply {
                id, ok: Some(_), ..
            } => (id, "ok".into()),
            Control::AgentReply {
                id, err: Some(e), ..
            } => (id, e.code),
            _ => panic!("not an agent_reply"),
        }
    }

    async fn quiet(ours: &mut UnixStream) {
        let read = timeout(Duration::from_millis(200), read_frame_async(ours)).await;
        assert!(read.is_err(), "the agent got a frame");
    }

    fn close(win: u32) -> Wait {
        Wait::Close { win }
    }

    /// The next reply on `ours` as an error: (code, msg).
    async fn reply_err(ours: &mut UnixStream) -> (String, String) {
        let frame = timeout(Duration::from_secs(2), read_frame_async(ours))
            .await
            .expect("no reply")
            .unwrap()
            .unwrap();
        match Control::decode(&frame.payload).unwrap() {
            Control::AgentReply { err: Some(e), .. } => (e.code, e.msg),
            _ => panic!("not an error agent_reply"),
        }
    }

    /// A hub with phone `dev`'s session up (its helper queue's receiver kept alive).
    fn hub_with_dev() -> (Hub, mpsc::Receiver<Frame>) {
        let mut hub = Hub::new(None);
        let (tx, rx) = mpsc::channel(8);
        hub.session_up("dev", tx, "sha");
        (hub, rx)
    }

    fn notif_key(n: usize) -> String {
        format!("{n:032x}")
    }

    fn feed(hub: &mut Hub, key: &str, text: &str, when: u64) {
        hub.on_notif(
            "dev",
            key.to_owned(),
            "com.example.app".to_owned(),
            0,
            NotifText::new("Lantern test".into()),
            NotifText::new(text.into()),
            when,
            false,
        );
    }

    fn listed_keys(hub: &Hub) -> Vec<String> {
        hub.agents.notifs["dev"]
            .iter()
            .map(|l| l.key.clone())
            .collect()
    }

    /// Decision 8: at most [`MAX_LISTED`] per phone, the oldest dropped first.
    #[tokio::test]
    async fn list_is_capped() {
        let (mut hub, _rx) = hub_with_dev();
        for n in 0..=MAX_LISTED {
            feed(&mut hub, &notif_key(n), "x", n as u64);
        }
        let keys = listed_keys(&hub);
        assert_eq!(MAX_LISTED, 256);
        assert_eq!(keys.len(), 256);
        assert_eq!(keys[0], notif_key(1), "the first one is not gone");
        assert_eq!(keys[255], notif_key(256));
    }

    /// An update replaces its entry in place (and does not count twice against the cap).
    #[tokio::test]
    async fn update_keeps_its_place() {
        let (mut hub, _rx) = hub_with_dev();
        for n in 0..3 {
            feed(&mut hub, &notif_key(n), "x", n as u64);
        }
        feed(&mut hub, &notif_key(0), "y", 9);
        assert_eq!(
            listed_keys(&hub),
            [notif_key(0), notif_key(1), notif_key(2)]
        );
        let first = &hub.agents.notifs["dev"][0];
        assert_eq!((first.text.expose(), first.when), ("y", 9));
        // The session's end takes the list.
        hub.session_down("dev");
        assert!(!hub.agents.notifs.contains_key("dev"));
    }

    /// G1 (fix round 1): a clipboard call that found the phone locked carries the prompt's own
    /// fixed detail, never re-mapped.
    #[tokio::test]
    async fn clip_locked_message_keeps_the_prompt_detail() {
        use lantern_proto::unlock_detail::{NO_SAVED_PIN, SAVED_PIN_TRIED};
        let mut hub = Hub::new(None);
        let (cid, mut ours) = agent(&mut hub).await;
        let cases = [
            (
                UnlockOutcome::Waiting,
                Some(NO_SAVED_PIN),
                "phone locked; unlock attempted: waiting (no saved PIN)",
            ),
            (
                UnlockOutcome::Waiting,
                Some(SAVED_PIN_TRIED),
                "phone locked; unlock attempted: waiting (saved PIN already tried)",
            ),
            (
                UnlockOutcome::Waiting,
                Some("wrong PIN"),
                "phone locked; unlock attempted: waiting (wrong PIN)",
            ),
            (
                UnlockOutcome::Unlocked,
                None,
                "phone locked; unlock attempted: unlocked",
            ),
        ];
        for (outcome, detail, want) in cases {
            let wait = Wait::Unlock {
                serial: "dev".into(),
                clip: true,
            };
            let rid = hub.wait_for(cid, 1, Duration::from_secs(5), wait);
            hub.agent_unlock(AgentUnlock {
                ask: rid,
                outcome,
                detail,
            });
            assert_eq!(
                reply_err(&mut ours).await,
                (code::LOCKED.to_owned(), want.to_owned())
            );
        }
    }

    #[tokio::test]
    async fn rid_is_never_reused() {
        let mut hub = Hub::new(None);
        let (cid, _ours) = agent(&mut hub).await;
        let mut seen = Vec::new();
        for id in 0..5 {
            let rid = hub.wait_for(cid, id, Duration::from_secs(5), close(1));
            seen.push(rid);
            hub.answer(rid, Ok(AgentResult::Closed { win: 1 }));
        }
        // Answered entries leave no gap to refill, and dropped agents' ids are not reused.
        hub.drop_agent(cid);
        let (cid, _ours) = agent(&mut hub).await;
        seen.push(hub.wait_for(cid, 0, Duration::from_secs(5), close(1)));
        assert_eq!(seen, [1, 2, 3, 4, 5, 6]);
    }

    #[tokio::test]
    async fn answer_takes_only_its_rid() {
        let mut hub = Hub::new(None);
        let (cid, mut ours) = agent(&mut hub).await;
        let (other, mut theirs) = agent(&mut hub).await;
        let first = hub.wait_for(cid, 10, Duration::from_secs(5), close(1));
        let second = hub.wait_for(cid, 11, Duration::from_secs(5), close(2));
        let elsewhere = hub.wait_for(other, 10, Duration::from_secs(5), close(1));
        hub.answer(second, Ok(AgentResult::Closed { win: 2 }));
        assert_eq!(reply(&mut ours).await, (11, "ok".into()));
        assert!(hub.agents.pending.contains_key(&first));
        assert!(hub.agents.pending.contains_key(&elsewhere));
        // Its second answer, and an unknown rid, find nothing.
        hub.answer(second, Err(error(code::TIMEOUT, "late")));
        hub.answer(999, Err(error(code::TIMEOUT, "late")));
        quiet(&mut ours).await;
        quiet(&mut theirs).await;
        hub.answer(elsewhere, Err(error(code::WINDOW_CLOSED, "gone")));
        assert_eq!(reply(&mut theirs).await, (10, code::WINDOW_CLOSED.into()));
        quiet(&mut ours).await;
        assert!(hub.agents.pending.contains_key(&first));
    }

    #[tokio::test]
    async fn drop_agent_drops_only_agents() {
        let mut hub = Hub::new(None);
        let (_ours, theirs) = UnixStream::pair().unwrap();
        hub.add_client(theirs);
        let window = hub.next_cid;
        hub.drop_agent(window);
        assert!(
            hub.clients.contains_key(&window),
            "a non-agent client was dropped"
        );
        let (cid, _ours) = agent(&mut hub).await;
        hub.drop_agent(cid);
        assert!(!hub.clients.contains_key(&cid));
    }

    #[tokio::test]
    async fn close_without_a_link_is_answered_at_once() {
        let mut hub = Hub::new(None);
        let (cid, mut ours) = agent(&mut hub).await;
        hub.windows.insert(5, (999, "gone".into()));
        hub.agent_close(cid, 7, 5).await.unwrap();
        assert_eq!(reply(&mut ours).await, (7, code::NOT_CONNECTED.into()));
        assert!(
            hub.agents.pending.is_empty(),
            "the close waits for its limit"
        );
    }

    #[tokio::test]
    async fn expire_answers_timeout_once() {
        let mut hub = Hub::new(None);
        let (cid, mut ours) = agent(&mut hub).await;
        let due = hub.wait_for(cid, 1, Duration::ZERO, close(1));
        let later = hub.wait_for(cid, 2, Duration::from_secs(60), close(2));
        assert!(hub.agent_deadline().is_some_and(|d| d <= Instant::now()));
        hub.expire_agents();
        assert_eq!(reply(&mut ours).await, (1, code::TIMEOUT.into()));
        hub.expire_agents();
        quiet(&mut ours).await;
        assert!(!hub.agents.pending.contains_key(&due));
        assert!(hub.agents.pending.contains_key(&later));
        assert!(hub.agent_deadline().is_some_and(|d| d > Instant::now()));
    }

    // Fix round 1, I-B: nothing an agent pressed stays pressed.

    fn ev(f: &Frame) -> InputEvent {
        assert_eq!(f.kind, Kind::Input);
        InputEvent::decode(&f.payload).unwrap()
    }

    fn key(action: KeyAction, keycode: u32) -> InputEvent {
        InputEvent::Key {
            action,
            keycode,
            meta: 0,
            repeat: 0,
        }
    }

    /// A pending action on window `win` of phone `serial` (no task) whose gate is `gate`.
    fn act_entry(
        hub: &mut Hub,
        cid: u64,
        serial: &str,
        win: u32,
        helper: mpsc::Sender<Frame>,
        gate: ActGate,
    ) -> u64 {
        let wait = Wait::Act {
            serial: serial.into(),
            win,
            task: None,
            gate: Arc::new(StdMutex::new(gate)),
            helper,
        };
        hub.wait_for(cid, 1, Duration::from_secs(60), wait)
    }

    #[tokio::test]
    async fn key_stop_between_down_and_up_sends_key_up() {
        // The hub stops an action holding key 4 down: its up goes on that window's stream.
        let mut hub = Hub::new(None);
        let (cid, _ours) = agent(&mut hub).await;
        let (tx, mut rx) = mpsc::channel(8);
        let gate = ActGate {
            key: Some(4),
            ..ActGate::default()
        };
        let rid = act_entry(&mut hub, cid, "A", 3, tx.clone(), gate);
        hub.stop_act(rid);
        let up = rx.try_recv().expect("no key up");
        assert_eq!((up.stream, ev(&up)), (3, key(KeyAction::Up, 4)));
        assert!(rx.try_recv().is_err());
        // The task's own pause check between the down and the up releases it too.
        let user = UserActivity::default();
        user.mark("A", Instant::now());
        let (events, mut done) = mpsc::channel(1);
        let run = ActRun {
            rid: 9,
            serial: "A".into(),
            win: 3,
            size: (720, 1440),
            steps: hub.input_steps(3, agent_input::key_steps(4)),
            helper: tx,
            gate: Arc::new(StdMutex::new(ActGate::default())),
            user,
            pause: Duration::from_secs(60),
            events,
        };
        act(run).await;
        let down = rx.try_recv().unwrap();
        assert_eq!(ev(&down), key(KeyAction::Down, 4));
        let release = rx.try_recv().expect("the key stayed down");
        assert_eq!((release.stream, ev(&release)), (3, key(KeyAction::Up, 4)));
        match done.try_recv().unwrap() {
            ClientEvent::AgentDone { rid: 9, outcome } => {
                assert_eq!(outcome.unwrap_err().code, code::USER_ACTIVE)
            }
            _ => panic!("no AgentDone"),
        }
    }

    /// Phone `A` with a helper queue of `cap`, a window on it (720×1440, opened) and an agent
    /// whose `LongPress` 2000 ms on it is pressed; the action's deadline is 100 ms.
    async fn pressed(
        cap: usize,
    ) -> (
        Hub,
        mpsc::Sender<Frame>,
        mpsc::Receiver<Frame>,
        UnixStream,
        u32,
        UnixStream,
    ) {
        let mut hub = Hub::new(None);
        hub.set_agent_limits(AgentLimits {
            act_deadline: Some(Duration::from_millis(100)),
            ..AgentLimits::default()
        });
        let (tx, mut rx) = mpsc::channel(cap);
        hub.session_up("A", tx.clone(), "sha");
        let (mut window, theirs) = UnixStream::pair().unwrap();
        hub.add_client(theirs);
        let open = Control::Open {
            pkg: "com.x".into(),
            user: 0,
            w: 720,
            h: 1440,
            dpi: 160,
            activation_token: None,
            phone: Some("A".into()),
            sound: true,
            mic: true,
        };
        write_frame_async(&mut window, &control(0, open))
            .await
            .unwrap();
        let event = timeout(Duration::from_secs(2), hub.next_event())
            .await
            .unwrap();
        hub.on_client(event).await.unwrap();
        let win = rx.try_recv().unwrap().stream;
        let opened = Control::Opened {
            display: 7,
            task: 9,
            codec: "h264".into(),
            w: 720,
            h: 1440,
            moved: false,
            label: None,
            work: false,
        };
        hub.on_helper("A", control(win, opened)).await.unwrap();
        read_frame_async(&mut window).await.unwrap().unwrap();
        let (_, mut ours) = agent(&mut hub).await;
        let call = AgentCall::LongPress {
            win,
            x: 360,
            y: 720,
            ms: 2000,
            size: None,
        };
        write_frame_async(&mut ours, &control(0, Control::AgentCall { id: 1, call }))
            .await
            .unwrap();
        let event = timeout(Duration::from_secs(2), hub.next_event())
            .await
            .unwrap();
        hub.on_client(event).await.unwrap();
        let down = timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            ev(&down),
            InputEvent::Pointer {
                action: PointerAction::Down,
                ..
            }
        ));
        (hub, tx, rx, window, win, ours)
    }

    /// Fills the helper queue, then lets the action's deadline stop it: its cancel is owed.
    async fn owe_a_cancel(hub: &mut Hub, tx: &mpsc::Sender<Frame>, ours: &mut UnixStream) -> usize {
        let mut filled = 0;
        while tx.try_send(control(0, Control::Bye)).is_ok() {
            filled += 1;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        hub.expire_agents();
        assert_eq!(reply(ours).await, (1, code::TIMEOUT.into()));
        assert_eq!(
            hub.agents.owed["A"].frames.len(),
            1,
            "the cancel is not owed"
        );
        filled
    }

    /// His pointer down on `win`, sent by his window and handed to the hub.
    async fn his_down(
        hub: &mut Hub,
        window: &mut UnixStream,
        win: u32,
    ) -> Result<(), HelperWedged> {
        let down = InputEvent::Pointer {
            action: PointerAction::Down,
            id: 0,
            x: 0.1,
            y: 0.1,
            buttons: 1,
            pressure: 1.0,
        };
        write_frame_async(window, &input_frame(win, down))
            .await
            .unwrap();
        let event = timeout(Duration::from_secs(2), hub.next_event())
            .await
            .unwrap();
        hub.on_client(event).await
    }

    fn is_cancel(f: &Frame, win: u32) -> bool {
        f.stream == win
            && matches!(
                ev(f),
                InputEvent::Pointer {
                    action: PointerAction::Cancel,
                    id: 1,
                    x: 0.5,
                    y: 0.5,
                    ..
                }
            )
    }

    fn is_his_down(f: &Frame) -> bool {
        matches!(
            ev(f),
            InputEvent::Pointer {
                action: PointerAction::Down,
                id: 0,
                ..
            }
        )
    }

    #[tokio::test]
    async fn owed_cancel_reaches_the_helper_before_his_next_frame() {
        let (mut hub, tx, mut rx, mut window, win, mut ours) = pressed(4).await;
        let filled = owe_a_cancel(&mut hub, &tx, &mut ours).await;
        for _ in 0..filled {
            rx.try_recv().unwrap();
        }
        his_down(&mut hub, &mut window, win).await.unwrap();
        let first = rx.try_recv().expect("nothing reached the helper");
        assert!(
            is_cancel(&first, win),
            "his frame went before the owed cancel"
        );
        assert!(is_his_down(&rx.try_recv().unwrap()));
        assert!(rx.try_recv().is_err());
        assert!(!hub.agents.owed.contains_key("A"));
    }

    #[tokio::test]
    async fn owed_release_survives_a_full_queue() {
        let (mut hub, tx, mut rx, mut window, win, mut ours) = pressed(4).await;
        let filled = owe_a_cancel(&mut hub, &tx, &mut ours).await;
        // Past the old late send's 1 s, with the queue still full: the flush fails, the
        // cancel stays owed and his frame is not forwarded.
        let wedged = his_down(&mut hub, &mut window, win).await;
        assert!(wedged.is_err(), "a full queue for 1 s is a wedged helper");
        assert_eq!(
            hub.agents.owed["A"].frames.len(),
            1,
            "the owed cancel was dropped"
        );
        assert!(hub.agents.owed["A"].warned);
        for _ in 0..filled {
            rx.try_recv().unwrap();
        }
        assert!(
            rx.try_recv().is_err(),
            "the cancel went out behind the hub's back"
        );
        his_down(&mut hub, &mut window, win).await.unwrap();
        assert!(is_cancel(&rx.try_recv().unwrap(), win));
        assert!(is_his_down(&rx.try_recv().unwrap()));
    }

    /// A4 (I-C): an action that has sent its last frame is done, even when his input reaches
    /// the hub before its `AgentDone`.
    #[tokio::test]
    async fn finished_action_is_done_not_user_active() {
        let (mut hub, _tx, mut rx, _window, win, mut ours) = pressed(16).await;
        // Its up goes 2000 ms after the down (no restore: no PC-focused window).
        let up = timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            ev(&up),
            InputEvent::Pointer {
                action: PointerAction::Up,
                ..
            }
        ));
        let finished = || {
            hub.agents
                .pending
                .values()
                .any(|p| matches!(&p.wait, Wait::Act { gate, .. } if lock_gate(gate).finished))
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        while !finished() {
            assert!(Instant::now() < deadline, "the action never finished");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // His down, handed to the hub before the task's AgentDone.
        let owner = hub.windows[&win].0;
        let down = InputEvent::Pointer {
            action: PointerAction::Down,
            id: 0,
            x: 0.1,
            y: 0.1,
            buttons: 1,
            pressure: 1.0,
        };
        hub.on_client(ClientEvent::Frame(owner, input_frame(win, down)))
            .await
            .unwrap();
        assert!(is_his_down(&rx.try_recv().unwrap()));
        let event = timeout(Duration::from_secs(2), hub.next_event())
            .await
            .unwrap();
        hub.on_client(event).await.unwrap();
        assert_eq!(
            reply(&mut ours).await,
            (1, "ok".into()),
            "a finished action was not done"
        );
    }

    // Fix round 2 (L1, L2): an owed release does not wait for the next frame to its phone.

    /// What the run loop does after an arm that can owe a release, and on its retry timer while
    /// one is owed (`daemon/mod.rs` `drive`).
    async fn run_loop_flush(hub: &mut Hub) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while let Some(retry) = hub.owed_retry() {
            assert!(
                Instant::now() < deadline,
                "the owed release was never flushed"
            );
            assert!(
                hub.flush_all_owed(&[]).await.is_empty(),
                "flush reported a wedged helper"
            );
            if hub.owed_retry().is_some() {
                tokio::time::sleep(retry).await;
            }
        }
    }

    #[tokio::test]
    async fn owed_release_from_a_deadline_is_sent_without_further_traffic() {
        let (mut hub, tx, mut rx, _window, win, mut ours) = pressed(4).await;
        let filled = owe_a_cancel(&mut hub, &tx, &mut ours).await;
        for _ in 0..filled {
            rx.try_recv().unwrap();
        }
        // No other frame for that phone: the run loop's own flush sends it.
        assert_eq!(hub.owed_retry(), Some(OWED_RETRY));
        run_loop_flush(&mut hub).await;
        let cancel = timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            is_cancel(&cancel, win),
            "the helper did not read the cancel"
        );
        assert!(rx.try_recv().is_err());
        assert_eq!(hub.owed_retry(), None);
    }

    #[tokio::test]
    async fn owed_release_goes_before_an_unlock() {
        let (mut hub, tx, mut rx, _window, win, mut ours) = pressed(4).await;
        let filled = owe_a_cancel(&mut hub, &tx, &mut ours).await;
        for _ in 0..filled {
            rx.try_recv().unwrap();
        }
        let locked = Control::Locked {
            reason: lantern_proto::LockReason::Open,
        };
        hub.on_helper("A", control(0, locked)).await.unwrap();
        let pin = crate::unlock::Pin::parse("1234".into()).unwrap();
        assert_eq!(hub.send_unlock("A", 1, 0, pin).await, Ok(true));
        assert!(
            is_cancel(&rx.try_recv().unwrap(), win),
            "the unlock went first"
        );
        let unlock = rx.try_recv().unwrap();
        assert!(matches!(
            Control::decode(&unlock.payload),
            Ok(Control::Unlock { .. })
        ));
        assert!(rx.try_recv().is_err());
    }

    /// S2: an owed release goes before a PC clipboard frame to that phone.
    #[tokio::test]
    async fn owed_release_goes_before_a_pc_clip() {
        let (mut hub, tx, mut rx, _window, win, mut ours) = pressed(4).await;
        let filled = owe_a_cancel(&mut hub, &tx, &mut ours).await;
        for _ in 0..filled {
            rx.try_recv().unwrap();
        }
        let offer = crate::clipboard::PcOffer {
            mimes: vec!["text/plain;charset=utf-8".into()],
            text: Some("pc".into()),
            secret: false,
        };
        assert!(hub.on_pc_clip(offer).await.is_empty());
        assert!(
            is_cancel(&rx.try_recv().unwrap(), win),
            "the clip went first"
        );
        let clip = rx.try_recv().unwrap();
        assert!(matches!(
            Control::decode(&clip.payload),
            Ok(Control::Clip { .. })
        ));
        assert!(rx.try_recv().is_err());
        assert!(!hub.agents.owed.contains_key("A"));
    }

    /// B-N1: the end-of-turn flush skips phones already found wedged this turn (no second 1 s
    /// wait in one turn); their releases stay owed.
    #[tokio::test]
    async fn end_of_turn_flush_skips_a_phone_already_wedged() {
        let (mut hub, tx, _rx, _window, _win, mut ours) = pressed(4).await;
        owe_a_cancel(&mut hub, &tx, &mut ours).await;
        let started = Instant::now();
        let wedged = hub.flush_all_owed(&["A".to_owned()]).await;
        assert!(wedged.is_empty());
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "waited on a wedged phone"
        );
        assert_eq!(
            hub.agents.owed["A"].frames.len(),
            1,
            "the skipped release was dropped"
        );
    }
}
