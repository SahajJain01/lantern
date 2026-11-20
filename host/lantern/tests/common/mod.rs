//! Shared by the notification tests (`tests/unlock.rs`, `tests/connect.rs`): a private
//! `dbus-daemon` with no service directories (never the real session bus) and a fake
//! `org.freedesktop.Notifications` that records `Notify`/`CloseNotification` and emits
//! `ActionInvoked`, `NotificationClosed` and `ActivationToken`; and [`capture`], the log capture
//! for tests that assert on log lines.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::{Child, Command as Process, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zbus::zvariant::OwnedValue;
use zbus::{connection, Connection};

static DIRS: AtomicUsize = AtomicUsize::new(0);

/// A fresh scratch directory under `$TMPDIR`, named after the test binary's `prefix`.
pub fn scratch(prefix: &str) -> PathBuf {
    let n = DIRS.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lantern-{prefix}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A private session bus in a scratch directory, killed (and the directory removed) on drop.
pub struct Bus {
    child: Child,
    pub dir: PathBuf,
    pub address: String,
}

impl Bus {
    /// A session bus with no service directories: nothing is ever bus-activated on it (the
    /// stock session config would start Plasma's notification service for a missing server).
    pub fn start() -> Self {
        let dir = scratch("bus");
        let config = dir.join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN\"\n                  \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
                 <busconfig><type>session</type><listen>unix:dir={}</listen>\
                 <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
                 <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>\n",
                dir.display()
            ),
        )
        .unwrap();
        let mut child = Process::new("dbus-daemon")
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

    pub async fn connect(&self) -> Connection {
        connection::Builder::address(self.address.as_str())
            .unwrap()
            .build()
            .await
            .unwrap()
    }

    /// The fake notification server on its own connection, recording into `calls`.
    pub async fn serve_notes(&self, calls: Arc<Mutex<Vec<Call>>>) -> Connection {
        self.serve_notes_with(calls, Arc::new(AtomicBool::new(true)))
            .await
    }

    /// The fake server whose `GetServerInformation` fails while `answers` is false (a server
    /// that a health probe never finds).
    pub async fn serve_notes_with(
        &self,
        calls: Arc<Mutex<Vec<Call>>>,
        answers: Arc<AtomicBool>,
    ) -> Connection {
        self.serve_notes_full(calls, answers, Arc::new(AtomicBool::new(false)))
            .await
    }

    /// The fake server whose `Notify` also fails (with an error, recording nothing) while
    /// `fail` is set.
    pub async fn serve_notes_full(
        &self,
        calls: Arc<Mutex<Vec<Call>>>,
        answers: Arc<AtomicBool>,
        fail: Arc<AtomicBool>,
    ) -> Connection {
        self.serve_notes_dismissing(calls, answers, fail, Arc::new(AtomicBool::new(false)))
            .await
    }

    /// The fake server that, while `dismiss_on_replace` is set, answers a replacing `Notify`
    /// as a dismissal racing an update would reach lanternd: it first emits
    /// `NotificationClosed(replaces_id, 2)`, then re-creates the notification under the same id
    /// and replies (as Plasma does for a replace of a missing id).
    pub async fn serve_notes_dismissing(
        &self,
        calls: Arc<Mutex<Vec<Call>>>,
        answers: Arc<AtomicBool>,
        fail: Arc<AtomicBool>,
        dismiss_on_replace: Arc<AtomicBool>,
    ) -> Connection {
        connection::Builder::address(self.address.as_str())
            .unwrap()
            .serve_at(
                NOTES_PATH,
                Notes {
                    calls,
                    next: AtomicU32::new(0),
                    answers,
                    fail,
                    dismiss_on_replace,
                },
            )
            .unwrap()
            .name(NOTES)
            .unwrap()
            .build()
            .await
            .unwrap()
    }

    /// The notification server restarts (as plasmashell does): the fake server on `old` leaves
    /// the bus (its unique name with it), and a new one under a new unique name, numbering ids
    /// from 1 again, records into `calls`.
    pub async fn restart_notes(
        &self,
        old: Connection,
        calls: Arc<Mutex<Vec<Call>>>,
        answers: Arc<AtomicBool>,
    ) -> Connection {
        let name = old.unique_name().expect("connected").to_owned();
        old.close().await.unwrap();
        let probe = self.connect().await;
        let dbus = zbus::fdo::DBusProxy::new(&probe).await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while dbus
            .name_has_owner(name.as_ref().into())
            .await
            .unwrap_or(true)
            || dbus
                .name_has_owner(NOTES.try_into().unwrap())
                .await
                .unwrap()
        {
            assert!(
                Instant::now() < deadline,
                "the old server did not leave the bus"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let new = self.serve_notes_with(calls, answers).await;
        assert_ne!(new.unique_name(), Some(&name), "a new unique name");
        new
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Notify {
        id: u32,
        app_name: String,
        replaces: u32,
        icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        urgency: Option<u8>,
        /// The string-valued hints (`desktop-entry`, `x-kde-origin-name`).
        hints: BTreeMap<String, String>,
    },
    Close(u32),
}

/// The fake notification server.
pub struct Notes {
    pub calls: Arc<Mutex<Vec<Call>>>,
    pub next: AtomicU32,
    /// Whether `GetServerInformation` answers.
    pub answers: Arc<AtomicBool>,
    /// Whether `Notify` fails.
    pub fail: Arc<AtomicBool>,
    /// Whether a replacing `Notify` emits `NotificationClosed(replaces_id, 2)` before its reply.
    pub dismiss_on_replace: Arc<AtomicBool>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notes {
    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        #[zbus(connection)] conn: &Connection,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> zbus::fdo::Result<u32> {
        assert_eq!(expire_timeout, -1);
        if self.fail.load(Ordering::SeqCst) {
            return Err(zbus::fdo::Error::Failed("failing on purpose".into()));
        }
        if replaces_id != 0 && self.dismiss_on_replace.load(Ordering::SeqCst) {
            // Sent (and numbered by the bus) before this call's reply.
            emit_closed(conn, replaces_id, 2).await;
        }
        let id = if replaces_id != 0 {
            replaces_id
        } else {
            self.next.fetch_add(1, Ordering::SeqCst) + 1
        };
        let urgency = hints.get("urgency").and_then(|v| u8::try_from(v).ok());
        let hints = hints
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), String::try_from(v.try_clone().ok()?).ok()?)))
            .collect();
        self.calls.lock().unwrap().push(Call::Notify {
            id,
            app_name,
            replaces: replaces_id,
            icon: app_icon,
            summary,
            body,
            actions,
            urgency,
            hints,
        });
        Ok(id)
    }

    fn close_notification(&self, id: u32) {
        self.calls.lock().unwrap().push(Call::Close(id));
    }

    fn get_server_information(&self) -> zbus::fdo::Result<(String, String, String, String)> {
        if !self.answers.load(Ordering::SeqCst) {
            return Err(zbus::fdo::Error::Failed("not answering".into()));
        }
        Ok((
            "fake".into(),
            "lantern-tests".into(),
            "1".into(),
            "1.2".into(),
        ))
    }
}

pub const NOTES: &str = "org.freedesktop.Notifications";
pub const NOTES_PATH: &str = "/org/freedesktop/Notifications";

/// Emits `ActionInvoked(id, action)` from `conn`, as Plasma does on a click.
pub async fn emit_action(conn: &Connection, id: u32, action: &str) {
    conn.emit_signal(
        None::<zbus::names::BusName<'_>>,
        NOTES_PATH,
        NOTES,
        "ActionInvoked",
        &(id, action),
    )
    .await
    .unwrap();
}

/// Emits `NotificationClosed(id, reason)` from `conn` (1 expired, 2 dismissed, 3 closed by a
/// call, 4 undefined).
pub async fn emit_closed(conn: &Connection, id: u32, reason: u32) {
    conn.emit_signal(
        None::<zbus::names::BusName<'_>>,
        NOTES_PATH,
        NOTES,
        "NotificationClosed",
        &(id, reason),
    )
    .await
    .unwrap();
}

/// Emits `ActivationToken(id, token)` from `conn`, as Plasma does just before `ActionInvoked`.
pub async fn emit_token(conn: &Connection, id: u32, token: &str) {
    conn.emit_signal(
        None::<zbus::names::BusName<'_>>,
        NOTES_PATH,
        NOTES,
        "ActivationToken",
        &(id, token),
    )
    .await
    .unwrap();
}

pub async fn wait_for<T>(what: &str, within: Duration, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + within;
    loop {
        if let Some(value) = f() {
            return value;
        }
        assert!(Instant::now() < deadline, "{what}: not within {within:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Log capture for an integration test binary: one global subscriber (every level, every
/// target), installed once, whose writer appends to the calling thread's capture buffer and
/// drops output on threads with none. A scoped `with_default` subscriber misses lines: a callsite
/// first hit on another test thread with no subscriber caches `Interest::never`. Use it from a
/// `current_thread` runtime, so the task under test logs on the capturing thread.
pub mod capture {
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex, Once};

    thread_local! {
        static BUF: RefCell<Option<Arc<Mutex<Vec<u8>>>>> = const { RefCell::new(None) };
    }

    struct Writer;

    impl std::io::Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            BUF.with(|b| {
                if let Some(buf) = &*b.borrow() {
                    buf.lock().unwrap().extend_from_slice(bytes);
                }
            });
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn install() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let subscriber = tracing_subscriber::fmt()
                .with_writer(|| Writer)
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .expect("no other global subscriber in this test binary");
        });
    }

    /// Captures this thread's log output until the returned guard drops.
    pub fn start() -> Capture {
        install();
        let log = Log::default();
        BUF.with(|b| *b.borrow_mut() = Some(log.0.clone()));
        Capture { log }
    }

    /// The capture: stops when dropped.
    pub struct Capture {
        pub log: Log,
    }

    impl Drop for Capture {
        fn drop(&mut self) {
            BUF.with(|b| *b.borrow_mut() = None);
        }
    }

    /// The captured output so far.
    #[derive(Clone, Default)]
    pub struct Log(Arc<Mutex<Vec<u8>>>);

    impl Log {
        pub fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
        pub fn count(&self, level: &str, needle: &str) -> usize {
            self.text()
                .lines()
                .filter(|l| l.contains(level) && l.contains(needle))
                .count()
        }
    }
}
