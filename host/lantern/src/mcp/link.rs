//! The agent connection from `lantern mcp` to lanternd: one long-lived socket (first frame
//! `agent`), opened at the first call and again after it ends. Every call gets this process's own
//! id (from 1, never reused); one reader task hands each `agent_reply` to the call with its id.
//!
//! Nothing here logs a call, a reply or a frame: ids, the connection's number and counts only.

use std::collections::HashMap;
use std::os::fd::{AsRawFd, RawFd};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lantern_proto::{
    code, read_frame_async, write_frame_async, AgentCall, AgentError, AgentResult, Control, Frame,
    Kind,
};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::UnixStream;
use tokio::sync::oneshot;

use crate::daemon::ipc::{runtime_dir, socket_path_in};

/// No lanternd listens on the socket.
pub const NOT_RUNNING: &str = "lanternd is not running";
/// lanternd ended the connection (stopped, restarted, crashed).
pub const CLOSED: &str = "lanternd closed the connection";
/// lanternd answered the `agent` frame with an error: it does not know agents.
pub const OLDER: &str =
    "lanternd is older than this lantern; restart it (or install the same build)";
/// A call's frame could not be written whole in time (lanternd stopped reading) or its write
/// failed: the connection was ended.
pub const CUT: &str = "lanternd stopped reading the connection; it was closed";
/// lanternd's answer when it already has `MAX_AGENTS` agent connections.
const TOO_MANY_AGENTS: &str = "too many agent connections";

type Reply = Result<AgentResult, AgentError>;

/// Where lanternd listens.
#[derive(Clone)]
enum Target {
    /// `$XDG_RUNTIME_DIR/lantern/daemon.sock`, read at each connect.
    Env,
    Path(PathBuf),
}

/// One connection: its number, its writer and the calls waiting on it.
struct Conn {
    generation: u64,
    alive: bool,
    writer: Arc<tokio::sync::Mutex<OwnedWriteHalf>>,
    /// The socket's descriptor, open while `writer` is (to shut the socket without its lock).
    fd: RawFd,
    waiting: HashMap<u64, oneshot::Sender<Reply>>,
}

/// While a call's frame is being written: if the write does not end (the call is cancelled or
/// its limit passes mid-frame), dropping this ends the connection, as a cut frame would make
/// lanternd misread every later one.
struct Writing<'a> {
    link: &'a Link,
    generation: u64,
    done: bool,
}

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        if !self.done {
            self.link.end(self.generation, CUT);
        }
    }
}

struct State {
    next_id: u64,
    generation: u64,
    conn: Option<Conn>,
}

struct Inner {
    target: Target,
    state: Mutex<State>,
    /// Held while connecting, so concurrent calls open one connection.
    connecting: tokio::sync::Mutex<()>,
}

/// A handle on the agent connection; clones share it (each concurrent call uses its own clone).
#[derive(Clone)]
pub struct Link {
    inner: Arc<Inner>,
}

fn not_connected(msg: &str) -> AgentError {
    AgentError::new(code::NOT_CONNECTED, msg)
}

impl Default for Link {
    fn default() -> Self {
        Self::new()
    }
}

impl Link {
    /// lanternd at `$XDG_RUNTIME_DIR/lantern/daemon.sock`.
    pub fn new() -> Self {
        Self::with(Target::Env)
    }

    /// lanternd at `sock` (tests).
    pub fn at(sock: PathBuf) -> Self {
        Self::with(Target::Path(sock))
    }

    fn with(target: Target) -> Self {
        Link {
            inner: Arc::new(Inner {
                target,
                state: Mutex::new(State {
                    next_id: 1,
                    generation: 0,
                    conn: None,
                }),
                connecting: tokio::sync::Mutex::new(()),
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The number of the latest connection (0 before the first). Window ids and snapshots
    /// belong to one connection.
    pub fn generation(&self) -> u64 {
        self.state().generation
    }

    /// Calls waiting for their reply now (tests).
    pub fn waiting(&self) -> usize {
        self.state().conn.as_ref().map_or(0, |c| c.waiting.len())
    }

    /// Sends `call` and waits at most `limit` for its reply.
    pub async fn call(&mut self, call: AgentCall, limit: Duration) -> Reply {
        self.call_on(call, limit, None).await.0
    }

    /// As [`Link::call`]; with `generation`, a call is sent only on that connection (one that
    /// names a window lanternd listed there), else refused `no_window`. Returns the number of
    /// the connection that answered (or would have).
    pub async fn call_on(
        &mut self,
        call: AgentCall,
        limit: Duration,
        generation: Option<u64>,
    ) -> (Reply, u64) {
        let (generation_now, id, rx, writer) = match self.register(generation).await {
            Ok(registered) => registered,
            Err((err, g)) => return (Err(err), g),
        };
        let frame = Frame {
            kind: Kind::Control,
            stream: 0,
            payload: Control::AgentCall { id, call }.encode(),
        };
        let deadline = tokio::time::Instant::now() + limit;
        // The write is bounded too (it holds the connection's writer). A write that fails, is
        // cut by the limit or is cancelled ends the connection (S3).
        let write = async {
            let mut w = writer.lock().await;
            let mut writing = Writing {
                link: self,
                generation: generation_now,
                done: false,
            };
            let wrote = write_frame_async(&mut *w, &frame).await.is_ok();
            writing.done = wrote;
            wrote
        };
        match tokio::time::timeout_at(deadline, write).await {
            Ok(true) => {}
            Ok(false) | Err(_) => {
                self.end(generation_now, CUT);
                tracing::debug!(id, "mcp: call not written; connection ended");
                return (Err(not_connected(CUT)), generation_now);
            }
        }
        let wait = async { rx.await.unwrap_or_else(|_| Err(not_connected(CLOSED))) };
        match tokio::time::timeout_at(deadline, wait).await {
            Ok(reply) => (reply, generation_now),
            Err(_) => {
                // The late reply must find nothing: drop this id now.
                self.forget(generation_now, id);
                tracing::debug!(id, "mcp: lanternd did not answer in time");
                let msg = format!("lanternd did not answer within {} s", limit.as_secs());
                (Err(AgentError::new(code::TIMEOUT, msg)), generation_now)
            }
        }
    }

    /// Ends connection `generation` (if it is still the live one): no call registers on it
    /// again, its socket is shut both ways (lanternd and the reader see its end), and every
    /// waiting call gets `not_connected` (`why`) at once. The next call connects again.
    fn end(&self, generation: u64, why: &str) {
        let waiting = {
            let mut st = self.state();
            match st
                .conn
                .as_mut()
                .filter(|c| c.generation == generation && c.alive)
            {
                Some(conn) => {
                    conn.alive = false;
                    // SAFETY: `fd` is the socket `conn.writer` keeps open; shutdown closes
                    // nothing, it only ends both directions.
                    unsafe { libc::shutdown(conn.fd, libc::SHUT_RDWR) };
                    std::mem::take(&mut conn.waiting)
                }
                None => return,
            }
        };
        tracing::info!(
            generation,
            failed = waiting.len(),
            "mcp: lanternd connection ended after a write that did not finish"
        );
        for (_, tx) in waiting {
            let _ = tx.send(Err(not_connected(why)));
        }
    }

    fn forget(&self, generation: u64, id: u64) {
        let mut st = self.state();
        if let Some(conn) = st.conn.as_mut().filter(|c| c.generation == generation) {
            conn.waiting.remove(&id);
        }
    }

    /// A live connection (made now if there is none) with a waiter for a new id.
    #[allow(clippy::type_complexity)]
    async fn register(
        &self,
        want: Option<u64>,
    ) -> Result<
        (
            u64,
            u64,
            oneshot::Receiver<Reply>,
            Arc<tokio::sync::Mutex<OwnedWriteHalf>>,
        ),
        (AgentError, u64),
    > {
        if let Some(registered) = self.try_register(want)? {
            return Ok(registered);
        }
        let _connecting = self.inner.connecting.lock().await;
        if let Some(registered) = self.try_register(want)? {
            return Ok(registered);
        }
        self.connect().await?;
        self.try_register(want)?
            .ok_or_else(|| (not_connected(CLOSED), self.generation()))
    }

    /// On the live connection, if any. A connection other than `want` refuses.
    #[allow(clippy::type_complexity)]
    fn try_register(
        &self,
        want: Option<u64>,
    ) -> Result<
        Option<(
            u64,
            u64,
            oneshot::Receiver<Reply>,
            Arc<tokio::sync::Mutex<OwnedWriteHalf>>,
        )>,
        (AgentError, u64),
    > {
        let mut st = self.state();
        let id = st.next_id;
        let Some(conn) = st.conn.as_mut().filter(|c| c.alive) else {
            return Ok(None);
        };
        let generation = conn.generation;
        if want.is_some_and(|w| w != generation) {
            return Err((
                AgentError::new(code::NO_WINDOW, super::tools::NOT_LISTED),
                generation,
            ));
        }
        let (tx, rx) = oneshot::channel();
        conn.waiting.insert(id, tx);
        let writer = conn.writer.clone();
        st.next_id += 1;
        Ok(Some((generation, id, rx, writer)))
    }

    async fn connect(&self) -> Result<(), (AgentError, u64)> {
        let generation = self.generation();
        let sock = match &self.inner.target {
            Target::Path(p) => p.clone(),
            Target::Env => match runtime_dir() {
                Ok(dir) => socket_path_in(&dir),
                Err(_) => {
                    let msg = format!("{NOT_RUNNING} (XDG_RUNTIME_DIR is not set)");
                    return Err((not_connected(&msg), generation));
                }
            },
        };
        let Ok(stream) = UnixStream::connect(&sock).await else {
            return Err((not_connected(NOT_RUNNING), generation));
        };
        let (mut rd, mut wr) = stream.into_split();
        let hello = Frame {
            kind: Kind::Control,
            stream: 0,
            payload: Control::Agent.encode(),
        };
        if write_frame_async(&mut wr, &hello).await.is_err() {
            return Err((not_connected(CLOSED), generation));
        }
        let generation = {
            let mut st = self.state();
            st.generation += 1;
            st.conn = Some(Conn {
                generation: st.generation,
                alive: true,
                fd: wr.as_ref().as_raw_fd(),
                writer: Arc::new(tokio::sync::Mutex::new(wr)),
                waiting: HashMap::new(),
            });
            st.generation
        };
        tracing::info!(generation, "mcp: connected to lanternd");
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let end = loop {
                let frame = match read_frame_async(&mut rd).await {
                    Ok(Some(frame)) => frame,
                    Ok(None) | Err(_) => break CLOSED,
                };
                let decoded = (frame.kind == Kind::Control && frame.stream == 0)
                    .then(|| Control::decode(&frame.payload).ok())
                    .flatten();
                match decoded {
                    Some(Control::AgentReply { id, ok, err }) => {
                        let reply = match (ok, err) {
                            (Some(ok), None) => Ok(ok),
                            (None, Some(err)) => Err(err),
                            _ => Err(AgentError::new(
                                code::BAD_REQUEST,
                                "lanternd sent a reply Lantern can't use",
                            )),
                        };
                        let waiter = {
                            let mut st = lock(&inner);
                            st.conn
                                .as_mut()
                                .filter(|c| c.generation == generation)
                                .and_then(|c| c.waiting.remove(&id))
                        };
                        match waiter {
                            Some(tx) => {
                                let _ = tx.send(reply);
                            }
                            None => tracing::debug!(id, "mcp: reply for no waiting call dropped"),
                        }
                    }
                    Some(Control::Error { msg, .. }) if msg == TOO_MANY_AGENTS => {
                        break "lanternd has too many agent connections; try again later"
                    }
                    Some(Control::Error { .. }) => break OLDER,
                    _ => {
                        tracing::debug!(
                            stream = frame.stream,
                            len = frame.payload.len(),
                            "mcp: unexpected frame from lanternd dropped"
                        );
                    }
                }
            };
            // Every waiting call is answered at once; the next call connects again.
            let waiting = {
                let mut st = lock(&inner);
                match st.conn.as_mut().filter(|c| c.generation == generation) {
                    Some(conn) => {
                        conn.alive = false;
                        std::mem::take(&mut conn.waiting)
                    }
                    None => HashMap::new(),
                }
            };
            tracing::info!(
                generation,
                failed = waiting.len(),
                "mcp: lanternd connection ended"
            );
            for (_, tx) in waiting {
                let _ = tx.send(Err(not_connected(end)));
            }
        });
        Ok(())
    }
}

fn lock(inner: &Inner) -> std::sync::MutexGuard<'_, State> {
    inner
        .state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::UnixListener;

    static DIRS: AtomicUsize = AtomicUsize::new(0);
    const STEP: Duration = Duration::from_secs(2);

    fn sock() -> PathBuf {
        let n = DIRS.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("lantern-link-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("d.sock")
    }

    fn control(c: Control) -> Frame {
        Frame {
            kind: Kind::Control,
            stream: 0,
            payload: c.encode(),
        }
    }

    /// A fake lanternd: accepts one connection, checks the `agent` first frame, returns it.
    async fn accept(listener: &UnixListener) -> UnixStream {
        let (mut s, _) = tokio::time::timeout(STEP, listener.accept())
            .await
            .expect("no connection")
            .unwrap();
        let first = read_frame_async(&mut s).await.unwrap().unwrap();
        assert_eq!(Control::decode(&first.payload).unwrap(), Control::Agent);
        s
    }

    async fn next_call(s: &mut UnixStream) -> (u64, AgentCall) {
        let f = tokio::time::timeout(STEP, read_frame_async(s))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        match Control::decode(&f.payload).unwrap() {
            Control::AgentCall { id, call } => (id, call),
            _ => panic!("not an agent_call"),
        }
    }

    fn reply(id: u64, ok: AgentResult) -> Frame {
        control(Control::AgentReply {
            id,
            ok: Some(ok),
            err: None,
        })
    }

    #[tokio::test]
    async fn no_lanternd_is_not_connected() {
        let mut link = Link::at(sock());
        let err = link.call(AgentCall::ListPhones, STEP).await.unwrap_err();
        assert_eq!(
            (err.code.as_str(), err.msg.as_str()),
            (code::NOT_CONNECTED, NOT_RUNNING)
        );
        assert_eq!(link.generation(), 0);
    }

    #[tokio::test]
    async fn ids_from_one_and_replies_by_id() {
        let path = sock();
        let listener = UnixListener::bind(&path).unwrap();
        let link = Link::at(path);
        let (mut a, mut b) = (link.clone(), link.clone());
        let ta = tokio::spawn(async move { a.call(AgentCall::ListPhones, STEP).await });
        let mut s = accept(&listener).await;
        let (id1, _) = next_call(&mut s).await;
        let tb =
            tokio::spawn(
                async move { b.call(AgentCall::ListWindows { serial: None }, STEP).await },
            );
        let (id2, _) = next_call(&mut s).await;
        assert_eq!((id1, id2), (1, 2));
        // Answered in reverse order: each call gets its own.
        write_frame_async(&mut s, &reply(2, AgentResult::Windows { windows: vec![] }))
            .await
            .unwrap();
        write_frame_async(&mut s, &reply(1, AgentResult::Phones { phones: vec![] }))
            .await
            .unwrap();
        assert_eq!(
            tb.await.unwrap(),
            Ok(AgentResult::Windows { windows: vec![] })
        );
        assert_eq!(
            ta.await.unwrap(),
            Ok(AgentResult::Phones { phones: vec![] })
        );
        assert_eq!(link.generation(), 1);
        assert_eq!(link.waiting(), 0);
    }

    #[tokio::test]
    async fn timeout_forgets_the_id_and_the_late_reply_is_dropped() {
        let path = sock();
        let listener = UnixListener::bind(&path).unwrap();
        let link = Link::at(path);
        let mut l2 = link.clone();
        let t = tokio::spawn(async move {
            l2.call(AgentCall::ListPhones, Duration::from_millis(150))
                .await
        });
        let mut s = accept(&listener).await;
        let (id1, _) = next_call(&mut s).await;
        let err = t.await.unwrap().unwrap_err();
        assert_eq!(err.code, code::TIMEOUT);
        // The id map has no entry left for it.
        assert_eq!(
            link.waiting(),
            0,
            "the timed-out call's id is still waiting"
        );
        // Its late reply is dropped; the next call (a new id) gets its own answer only.
        write_frame_async(&mut s, &reply(id1, AgentResult::Queued))
            .await
            .unwrap();
        let mut l3 = link.clone();
        let t = tokio::spawn(async move { l3.call(AgentCall::ListPhones, STEP).await });
        let (id2, _) = next_call(&mut s).await;
        assert_eq!(id2, id1 + 1);
        write_frame_async(&mut s, &reply(id2, AgentResult::Phones { phones: vec![] }))
            .await
            .unwrap();
        assert_eq!(t.await.unwrap(), Ok(AgentResult::Phones { phones: vec![] }));
        assert_eq!(link.waiting(), 0);
    }

    #[tokio::test]
    async fn eof_fails_waiting_calls_at_once_and_the_next_call_reconnects() {
        let path = sock();
        let listener = UnixListener::bind(&path).unwrap();
        let link = Link::at(path);
        let mut l2 = link.clone();
        let t = tokio::spawn(async move {
            l2.call(AgentCall::ReadTree { win: 1 }, Duration::from_secs(30))
                .await
        });
        let mut s = accept(&listener).await;
        next_call(&mut s).await;
        drop(s);
        let err = tokio::time::timeout(STEP, t)
            .await
            .expect("not answered at once")
            .unwrap()
            .unwrap_err();
        assert_eq!(
            (err.code.as_str(), err.msg.as_str()),
            (code::NOT_CONNECTED, CLOSED)
        );
        assert_eq!(link.waiting(), 0);
        // The next call reconnects (connection 2); a call checked against connection 1 is refused.
        let mut l3 = link.clone();
        let t = tokio::spawn(async move { l3.call_on(AgentCall::ListPhones, STEP, None).await });
        let mut s = accept(&listener).await;
        let (id, _) = next_call(&mut s).await;
        write_frame_async(&mut s, &reply(id, AgentResult::Phones { phones: vec![] }))
            .await
            .unwrap();
        let (r, generation) = t.await.unwrap();
        assert!(r.is_ok());
        assert_eq!(generation, 2);
        let mut l4 = link.clone();
        let (r, generation) = l4
            .call_on(AgentCall::ReadTree { win: 1 }, STEP, Some(1))
            .await;
        assert_eq!(r.unwrap_err().code, code::NO_WINDOW);
        assert_eq!(generation, 2);
        assert_eq!(link.waiting(), 0, "a refused call left a waiter");
    }

    /// H-M1/S3: a call whose frame cannot be written whole in time (lanternd stopped reading)
    /// ends the connection: it and every waiting call get `not_connected` at once, no waiter is
    /// left, lanternd sees the socket end, and the next call connects again.
    #[tokio::test]
    async fn a_cut_write_ends_the_connection() {
        let path = sock();
        let listener = UnixListener::bind(&path).unwrap();
        let link = Link::at(path);
        let mut waiter = link.clone();
        let pending = tokio::spawn(async move {
            waiter
                .call(AgentCall::ReadTree { win: 1 }, Duration::from_secs(30))
                .await
        });
        let mut s = accept(&listener).await;
        next_call(&mut s).await;
        // The fake lanternd reads nothing more; a 4 MiB call fills the socket mid-frame.
        let big = AgentCall::ListApps {
            serial: "x".repeat(4 << 20),
        };
        let mut cut = link.clone();
        let started = tokio::time::Instant::now();
        let err = tokio::time::timeout(STEP, cut.call(big, Duration::from_millis(300)))
            .await
            .expect("the write was not bounded")
            .unwrap_err();
        assert_eq!(
            (err.code.as_str(), err.msg.as_str()),
            (code::NOT_CONNECTED, CUT)
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        let err = tokio::time::timeout(Duration::from_millis(500), pending)
            .await
            .expect("the waiting call was not failed at once")
            .unwrap()
            .unwrap_err();
        assert_eq!(err.code, code::NOT_CONNECTED);
        assert_eq!(link.waiting(), 0, "a waiter was left");
        // lanternd's side ends (a cut frame, then EOF), within STEP.
        let ended = tokio::time::timeout(STEP, async {
            while let Ok(Some(_)) = read_frame_async(&mut s).await {}
        })
        .await;
        assert!(ended.is_ok(), "the connection was not shut");
        // The next call opens connection 2.
        let mut next = link.clone();
        let t = tokio::spawn(async move { next.call(AgentCall::ListPhones, STEP).await });
        let mut s = accept(&listener).await;
        let (id, _) = next_call(&mut s).await;
        write_frame_async(&mut s, &reply(id, AgentResult::Phones { phones: vec![] }))
            .await
            .unwrap();
        assert!(t.await.unwrap().is_ok());
        assert_eq!(link.generation(), 2);
    }

    /// H-M1: a call cancelled while its frame is half written ends the connection too.
    #[tokio::test]
    async fn a_cancelled_write_ends_the_connection() {
        let path = sock();
        let listener = UnixListener::bind(&path).unwrap();
        let link = Link::at(path);
        let mut waiter = link.clone();
        let pending = tokio::spawn(async move {
            waiter
                .call(AgentCall::ReadTree { win: 1 }, Duration::from_secs(30))
                .await
        });
        let mut s = accept(&listener).await;
        next_call(&mut s).await;
        let mut cut = link.clone();
        let big = tokio::spawn(async move {
            let call = AgentCall::ListApps {
                serial: "x".repeat(4 << 20),
            };
            cut.call(call, Duration::from_secs(30)).await
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        big.abort();
        let _ = big.await;
        let err = tokio::time::timeout(Duration::from_millis(500), pending)
            .await
            .expect("the waiting call was not failed at once")
            .unwrap()
            .unwrap_err();
        assert_eq!(
            (err.code.as_str(), err.msg.as_str()),
            (code::NOT_CONNECTED, CUT)
        );
        assert_eq!(link.waiting(), 0);
        let ended = tokio::time::timeout(STEP, async {
            while let Ok(Some(_)) = read_frame_async(&mut s).await {}
        })
        .await;
        assert!(ended.is_ok(), "the connection was not shut");
    }

    #[tokio::test]
    async fn an_error_answer_means_an_older_lanternd() {
        let path = sock();
        let listener = UnixListener::bind(&path).unwrap();
        let link = Link::at(path);
        let mut l2 = link.clone();
        let t = tokio::spawn(async move { l2.call(AgentCall::ListPhones, STEP).await });
        let mut s = accept(&listener).await;
        write_frame_async(
            &mut s,
            &control(Control::error("first frame must be open on stream 0")),
        )
        .await
        .unwrap();
        drop(s);
        let err = t.await.unwrap().unwrap_err();
        assert_eq!(
            (err.code.as_str(), err.msg.as_str()),
            (code::NOT_CONNECTED, OLDER)
        );
        // Too many agents is said as such.
        let mut l3 = link.clone();
        let t = tokio::spawn(async move { l3.call(AgentCall::ListPhones, STEP).await });
        let mut s = accept(&listener).await;
        write_frame_async(&mut s, &control(Control::error(TOO_MANY_AGENTS)))
            .await
            .unwrap();
        let err = t.await.unwrap().unwrap_err();
        assert_eq!(err.code, code::NOT_CONNECTED);
        assert!(err.msg.contains("too many"), "{}", err.msg);
        assert_eq!(link.generation(), 2);
    }
}
