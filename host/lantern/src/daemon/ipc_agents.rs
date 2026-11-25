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
    code, AgentApp, AgentCall, AgentPhone, AgentWindow, ImeOp, PointerAction, ShotPng, UiText,
    UiTreeJson,
};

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
    /// Each live phone's launcher apps, from its session's catalogue messages.
    pub(super) apps: HashMap<String, Apps>,
    /// Each window's display size, from its `opened` and `resized`.
    pub(super) sizes: HashMap<u32, (u32, u32)>,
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
    Open {
        serial: String,
        pkg: String,
        user: u32,
        win: Option<u32>,
    },
    /// `close_window`: the window's release.
    Close { win: u32 },
    /// `read_tree`: phone `serial`'s helper's `ui_tree_result` for window `win`.
    Tree { serial: String, win: u32 },
    /// `screenshot`: window `win`'s `shot_result`.
    Shot { win: u32 },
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
    pub(super) restore: Option<u32>,
    pub(super) restored: Option<u32>,
}

/// One frame of an action, `after` its start; `down` is how it moves the pointer
/// (`Some(Some(at))` pressed at `at`, `Some(None)` released, `None` unchanged). A `frame` of
/// `None` is the restore: a `focus` for the gate's `restore` window at that time, if any.
pub(super) struct ActStep {
    after: Duration,
    frame: Option<Frame>,
    down: Option<Option<(f32, f32)>>,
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

/// Queues a cancel the helper queue had no room for when the hub stopped its action: nothing
/// of that action can follow it, so it may wait (bounded) on its own.
fn late_cancel(late: Option<(mpsc::Sender<Frame>, Frame)>) {
    if let Some((helper, frame)) = late {
        tokio::spawn(async move {
            let _ = timeout(HELPER_SEND_TIMEOUT, helper.send(frame)).await;
        });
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
        if i > 0 {
            if let Some(left) = run.user.busy(&run.serial, Instant::now(), run.pause) {
                gate.stopped = true;
                if let Some(at) = gate.down.take() {
                    permit.send(input_frame(run.win, agent_input::cancel(at)));
                }
                return Some(Err(user_active(run.pause, left)));
            }
        }
        match step.frame {
            Some(frame) => permit.send(frame),
            None => match gate.restore.filter(|back| *back != run.win) {
                Some(back) => {
                    let focus = Control::Focus {
                        activation_token: None,
                    };
                    permit.send(control(back, focus));
                    gate.restored = Some(back);
                }
                None => drop(permit),
            },
        }
        if let Some(down) = step.down {
            gate.down = down;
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
        | AgentCall::OpenApp { serial, .. } => Some(serial),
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

/// The companion's msg when Sahaj switched the Lantern keyboard off.
const KEYBOARD_OFF: &str = "keyboard off in Lantern settings";

/// `ui_unavailable` for a node list Lantern can't use (the reason quotes nothing of it).
fn unusable_tree(why: lantern_proto::UiTreeError) -> AgentError {
    let msg = format!("the phone sent a tree Lantern can't use ({why})");
    error(code::UI_UNAVAILABLE, msg)
}

/// A checked action: its phone, window, the window's size, that session's helper queue, its
/// frames, whether it moves the phone's focus to the window, and whether it types.
pub(super) struct Planned {
    serial: String,
    win: u32,
    size: (u32, u32),
    helper: mpsc::Sender<Frame>,
    steps: Vec<ActStep>,
    moves_focus: bool,
    typing: bool,
}

impl Hub {
    /// The agent limits (tests pass smaller ones).
    pub fn set_agent_limits(&mut self, limits: AgentLimits) {
        self.agent_limits = limits;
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
                Wait::Act { .. } => "the action did not finish in time".to_owned(),
            };
            tracing::info!(rid, "agent request timed out");
            // A pressed pointer is cancelled: no touch stays down on the phone.
            late_cancel(self.stop_act(rid));
            self.answer(rid, Err(error(code::TIMEOUT, msg)));
        }
    }

    /// The windows to spawn for agents' `open_app` since the last call, `(serial, pkg, user)`:
    /// the run loop opens each with no activation token. Only those still waited for.
    pub fn take_agent_opens(&mut self) -> Vec<(String, String, u32)> {
        let opens = std::mem::take(&mut self.agents.opens);
        opens
            .into_iter()
            .filter(|(serial, pkg, user)| self.spawn_pending(serial, pkg, *user))
            .collect()
    }

    /// The run loop has no opener: the agents waiting for these spawns get `open_failed`.
    pub fn fail_agent_opens(&mut self, opens: Vec<(String, String, u32)>) {
        for (serial, pkg, user) in opens {
            let rids: Vec<u64> = self
                .agents
                .pending
                .iter()
                .filter(|(_, e)| {
                    matches!(&e.wait, Wait::Open { serial: s, pkg: p, user: u, win: None }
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
            matches!(&e.wait, Wait::Open { serial: s, pkg: p, user: u, win: None }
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
            late_cancel(self.stop_act(rid));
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
            call => self.agent_act(cid, id, call),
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
        let open = self
            .info
            .values()
            .find(|w| w.phone.as_deref() == Some(serial.as_str()) && w.pkg == pkg && w.user == user)
            .map(|w| w.id);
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
        to_helper(
            &serial,
            &helper,
            control(0, Control::UiTree { id: rid, win }),
        )
        .await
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
    /// out after this, a pressed pointer gets its `Cancel` (id 1, at that point) on the
    /// action's window stream to the same helper queue, and its task is aborted. Returns the
    /// cancel when that queue had no room for it (the caller queues it; nothing of the action
    /// can overtake it).
    pub(super) fn stop_act(&self, rid: u64) -> Option<(mpsc::Sender<Frame>, Frame)> {
        let Some(Wait::Act {
            win,
            task,
            gate,
            helper,
            ..
        }) = self.agents.pending.get(&rid).map(|p| &p.wait)
        else {
            return None;
        };
        let mut late = None;
        let mut gate = lock_gate(gate);
        gate.stopped = true;
        let pressed = gate.down.take();
        if let Some(at) = pressed {
            match helper.try_send(input_frame(*win, agent_input::cancel(at))) {
                Ok(()) | Err(TrySendError::Closed(_)) => {}
                Err(TrySendError::Full(frame)) => late = Some((helper.clone(), frame)),
            }
        }
        drop(gate);
        if let Some(task) = task {
            task.abort();
        }
        tracing::info!(
            rid,
            win,
            cancelled = pressed.is_some(),
            "agent action stopped"
        );
        late
    }

    /// His input on phone `serial` (before his frame is forwarded): every running action of
    /// that phone stops, its pressed pointer cancelled, and is answered `user_active`. Returns
    /// the cancels the helper queue had no room for: the caller queues them before his frame.
    pub(super) fn agents_his_input(&mut self, serial: &str) -> Vec<(mpsc::Sender<Frame>, Frame)> {
        let acts: Vec<u64> = self
            .agents
            .pending
            .iter()
            .filter(|(_, p)| matches!(&p.wait, Wait::Act { serial: s, .. } if s == serial))
            .map(|(rid, _)| *rid)
            .collect();
        let pause = self.agent_limits.user_pause;
        let mut late = Vec::new();
        for rid in acts {
            late.extend(self.stop_act(rid));
            self.answer(rid, Err(user_active(pause, pause)));
        }
        late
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
                lock_gate(gate).restore = self.restore_target(serial, *win);
            }
        }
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
                lock_gate(gate).restored.map(|back| (serial.clone(), back))
            }
            _ => None,
        };
        if let Some((serial, back)) = restored {
            self.focused_on_phone.insert(serial, (back, Instant::now()));
        }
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

    /// Whether phone `serial` has an action running (one per phone: one focused display and
    /// one Lantern keyboard).
    fn phone_acting(&self, serial: &str) -> bool {
        self.agents
            .pending
            .values()
            .any(|p| matches!(&p.wait, Wait::Act { serial: s, .. } if s == serial))
    }

    /// An input action (`tap`, `long_press`, `swipe`, `scroll`, `key`, `type`): checked, then
    /// run as one task in the hub's [`JoinSet`] that sends only on window `win`'s stream (and a
    /// restore on his window's) to that session's helper queue.
    fn agent_act(&mut self, cid: u64, id: u64, call: AgentCall) {
        match self.plan_act(&call) {
            Ok(planned) => self.start_act(cid, id, planned),
            Err(e) => self.reply_now(cid, id, Err(e)),
        }
    }

    fn start_act(&mut self, cid: u64, id: u64, planned: Planned) {
        let Planned {
            serial,
            win,
            size,
            helper,
            mut steps,
            moves_focus,
            typing,
        } = planned;
        let l = self.agent_limits;
        let now = Instant::now();
        // His PC-focused window on this phone (as it is when the action ends: the hub keeps
        // the gate's target current) gets the phone's focus back afterwards.
        let restore = self.restore_target(&serial, win);
        let last = steps.last().map_or(Duration::ZERO, |s| s.after);
        steps.push(ActStep {
            after: if typing { last + l.ime_settle } else { last },
            frame: None,
            down: None,
        });
        let length = steps.last().map_or(Duration::ZERO, |s| s.after);
        let limit = l.act_deadline.unwrap_or(if typing {
            ACT_MARGIN + 2 * l.ime_settle
        } else {
            length + ACT_MARGIN
        });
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
    /// snapshot size, one action per phone, the point, the gesture, the key, the keyboard).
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
            typing: false,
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
            AgentCall::Type { ref text, .. } => {
                self.type_steps(link, &mut planned, text)?;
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
            })
            .collect()
    }

    /// `type`: refused while the phone's lock is in the way or its keyboard is not ready; the
    /// commit goes after a `focus` (and the settle) unless the phone's focus is already on this
    /// window, waiting out the settle of the event that put it there. The text is never logged
    /// or formatted (`Control::Ime`'s derived `Debug` would print it).
    fn type_steps(
        &self,
        link: &Link,
        planned: &mut Planned,
        text: &UiText,
    ) -> Result<(), AgentError> {
        if link.locked {
            let msg = format!(
                "phone {} is locked; agents can't type while its lock is in the way",
                link.serial
            );
            return Err(error(code::LOCKED, msg));
        }
        match &link.companion {
            Some((CompanionState::Ready, msg)) if msg.as_deref() != Some(KEYBOARD_OFF) => {}
            Some((_, Some(msg))) => return Err(error(code::KEYBOARD_UNAVAILABLE, msg.clone())),
            _ => {
                let msg = "the Lantern keyboard is not ready on this phone";
                return Err(error(code::KEYBOARD_UNAVAILABLE, msg));
            }
        }
        if text.len() > MAX_IME_TEXT {
            let msg = format!("text is over {MAX_IME_TEXT} bytes");
            return Err(error(code::BAD_REQUEST, msg));
        }
        let win = planned.win;
        let settle = self.agent_limits.ime_settle;
        let now = Instant::now();
        let commit_after = match self.focused_on_phone.get(&planned.serial) {
            Some(&(on, at)) if on == win => (at + settle).saturating_duration_since(now),
            _ => {
                let focus = Control::Focus {
                    activation_token: None,
                };
                planned.steps.push(ActStep {
                    after: Duration::ZERO,
                    frame: Some(control(win, focus)),
                    down: None,
                });
                planned.moves_focus = true;
                settle
            }
        };
        let commit = Control::Ime {
            op: ImeOp::Commit,
            text: text.expose().to_owned(),
        };
        planned.steps.push(ActStep {
            after: commit_after,
            frame: Some(control(win, commit)),
            down: None,
        });
        planned.typing = true;
        Ok(())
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
                | Wait::Act { serial: s, .. }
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
        self.agents.opens.retain(|(s, ..)| s != serial);
    }

    /// Window `win` is being released: its size goes; a waiting `close` is answered closed, a
    /// waiting `open`, tree read, screenshot or action `window_closed` (an action's task is
    /// stopped by [`Self::answer`]).
    pub(super) fn agents_release(&mut self, win: u32) {
        self.agents.sizes.remove(&win);
        let mut closed = Vec::new();
        let mut gone = Vec::new();
        for (rid, p) in &self.agents.pending {
            match &p.wait {
                Wait::Close { win: w } if *w == win => closed.push(*rid),
                Wait::Open { win: Some(w), .. }
                | Wait::Shot { win: w }
                | Wait::Tree { win: w, .. }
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

    /// New window `win` claimed `serial|pkg:user`: every agent waiting for a spawn of that app
    /// on that phone waits for this window.
    pub(super) fn agents_bind(&mut self, serial: &str, pkg: &str, user: u32, win: u32) {
        for e in self.agents.pending.values_mut() {
            if let Wait::Open {
                serial: s,
                pkg: p,
                user: u,
                win: w @ None,
            } = &mut e.wait
            {
                if s == serial && p == pkg && *u == user {
                    *w = Some(win);
                }
            }
        }
    }

    /// Window `win`'s first `opened`: every agent waiting for it gets `opened`.
    pub(super) fn agents_opened(&mut self, win: u32) {
        for rid in self.open_waits(win) {
            self.answer(rid, Ok(AgentResult::Opened { win, reused: false }));
        }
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
}
