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

pub const SECRETS: &str = "org.freedesktop.secrets";
pub const SECRETS_PATH: &str = "/org/freedesktop/secrets";
pub const KDEWALLET: &str = "/org/freedesktop/secrets/collection/kdewallet";
/// A second wallet (collection) that is not the default one.
pub const OTHER_WALLET: &str = "/org/freedesktop/secrets/collection/other";

/// An attribute key prefix only the fake reads: an item with `fake-search:serial = s1` is
/// found by a search for `serial = s1` whatever its own `serial` says, and the prefixed keys
/// are left out of its `Attributes` property. This is how a test makes the service return an
/// item that names another phone.
pub const SEARCH_AS: &str = "fake-search:";

/// The fake `org.freedesktop.secrets` (Secret Service API 0.2, as `ksecretd` answers it): the
/// collection `kdewallet` under the alias `default`, and a second one, `other`, that only the
/// service-wide `SearchItems` reaches (any call against it is recorded as
/// [`SecretCall::OtherWallet`]). Never prints or `Debug`-formats an item's value.
#[derive(Default)]
pub struct FakeSecrets {
    pub items: Vec<FakeItem>,
    pub collection_locked: bool,
    /// `CreateItem` answers with a prompt path (and creates nothing).
    pub prompt_on_create: bool,
    /// `Delete` answers with a prompt path (and deletes nothing).
    pub prompt_on_delete: bool,
    /// Slept before every method reply (property reads included).
    pub delay: Option<Duration>,
    pub calls: Vec<SecretCall>,
    /// Runs inside `Delete`, before it answers (and without the state locked).
    pub on_delete: Option<Box<dyn Fn() + Send>>,
    /// Each `OpenSession`'s input: `s:<text>` for a string variant, else its signature.
    pub session_inputs: Vec<String>,
    /// The second wallet's items and whether it is locked.
    pub other_items: Vec<FakeItem>,
    pub other_locked: bool,
}

/// One stored item. No `Debug`: the value must never be printed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FakeItem {
    pub label: String,
    pub attrs: BTreeMap<String, String>,
    pub value: Vec<u8>,
    pub locked: bool,
}

impl FakeItem {
    /// An unlocked item `{application: lantern, serial}` holding `value`.
    pub fn lantern(serial: &str, value: &[u8]) -> Self {
        Self {
            label: format!("Lantern PIN for {serial}"),
            attrs: attrs(serial),
            value: value.to_vec(),
            locked: false,
        }
    }
}

/// `{application: lantern, serial}`.
pub fn attrs(serial: &str) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("application".to_owned(), "lantern".to_owned()),
        ("serial".to_owned(), serial.to_owned()),
    ])
}

/// What the fake was asked, in order. Indices are into `FakeSecrets::items` at the time of
/// the call; a secret value is never part of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretCall {
    OpenSession(String),
    ReadAlias(String),
    /// `Collection.SearchItems` on the default collection.
    Search(BTreeMap<String, String>),
    /// `Service.SearchItems`: a search over every collection.
    ServiceSearch(BTreeMap<String, String>),
    /// Any call against the second wallet or its items (the member's name).
    OtherWallet(String),
    GetSecret(usize),
    Create {
        label: String,
        attrs: BTreeMap<String, String>,
        replace: bool,
        content_type: String,
    },
    Delete(usize),
    Unlock,
    Prompt,
    CloseSession,
}

impl Bus {
    /// The fake Secret Service on its own connection, owning `org.freedesktop.secrets`.
    pub async fn serve_secrets(&self, state: Arc<Mutex<FakeSecrets>>) -> Connection {
        let shared = Arc::new(Shared::default());
        connection::Builder::address(self.address.as_str())
            .unwrap()
            .serve_at(
                SECRETS_PATH,
                SecretService {
                    state: state.clone(),
                    shared: shared.clone(),
                },
            )
            .unwrap()
            .serve_at(
                KDEWALLET,
                Collection {
                    state: state.clone(),
                    shared,
                },
            )
            .unwrap()
            .serve_at(OTHER_WALLET, OtherWallet { state })
            .unwrap()
            .name(SECRETS)
            .unwrap()
            .build()
            .await
            .unwrap()
    }
}

/// The fake's own bookkeeping (object path numbers, open sessions).
#[derive(Default)]
struct Shared {
    next: AtomicUsize,
    sessions: Mutex<std::collections::HashSet<String>>,
}

impl Shared {
    fn number(&self) -> usize {
        self.next.fetch_add(1, Ordering::SeqCst)
    }
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.Secret.Error")]
pub enum SecretError {
    #[zbus(error)]
    ZBus(zbus::Error),
    IsLocked(String),
    NoSession(String),
    NoSuchObject(String),
}

type Path = zbus::zvariant::OwnedObjectPath;

/// How an item object finds its item: label and attributes.
type ItemKey = (String, BTreeMap<String, String>);

fn path(s: &str) -> Path {
    Path::try_from(s.to_owned()).unwrap()
}

fn root() -> Path {
    path("/")
}

async fn pause(state: &Mutex<FakeSecrets>) {
    let delay = state.lock().unwrap().delay;
    if let Some(delay) = delay {
        tokio::time::sleep(delay).await;
    }
}

fn record(state: &Mutex<FakeSecrets>, call: SecretCall) {
    state.lock().unwrap().calls.push(call);
}

/// Registers a new prompt object and returns its path.
async fn new_prompt(
    server: &zbus::ObjectServer,
    state: &Arc<Mutex<FakeSecrets>>,
    shared: &Shared,
) -> Path {
    let at = format!("{SECRETS_PATH}/prompt/{}", shared.number());
    server
        .at(
            at.as_str(),
            Prompt {
                state: state.clone(),
            },
        )
        .await
        .unwrap();
    path(&at)
}

/// Registers an item object for `key` (label and attributes; it finds its item by them, so
/// deleting another item doesn't move it) and returns its path.
async fn new_item_path(
    server: &zbus::ObjectServer,
    state: &Arc<Mutex<FakeSecrets>>,
    shared: &Arc<Shared>,
    key: ItemKey,
) -> Path {
    let at = format!("{KDEWALLET}/{}", shared.number());
    server
        .at(
            at.as_str(),
            ItemObject {
                state: state.clone(),
                shared: shared.clone(),
                key,
            },
        )
        .await
        .unwrap();
    path(&at)
}

fn matches(item: &FakeItem, query: &BTreeMap<String, String>) -> bool {
    query.iter().all(|(k, v)| {
        item.attrs
            .get(&format!("{SEARCH_AS}{k}"))
            .or_else(|| item.attrs.get(k))
            == Some(v)
    })
}

struct SecretService {
    state: Arc<Mutex<FakeSecrets>>,
    shared: Arc<Shared>,
}

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl SecretService {
    async fn open_session(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        algorithm: String,
        input: OwnedValue,
    ) -> Result<(OwnedValue, Path), SecretError> {
        pause(&self.state).await;
        record(&self.state, SecretCall::OpenSession(algorithm.clone()));
        let input = match &*input {
            zbus::zvariant::Value::Str(text) => format!("s:{text}"),
            other => other.value_signature().to_string(),
        };
        self.state.lock().unwrap().session_inputs.push(input);
        if algorithm != "plain" {
            return Err(SecretError::ZBus(zbus::Error::Unsupported));
        }
        let at = format!("{SECRETS_PATH}/session/{}", self.shared.number());
        server
            .at(
                at.as_str(),
                Session {
                    state: self.state.clone(),
                    shared: self.shared.clone(),
                },
            )
            .await
            .unwrap();
        self.shared.sessions.lock().unwrap().insert(at.clone());
        // ksecretd answers `plain` with an empty byte array.
        let output = OwnedValue::try_from(zbus::zvariant::Value::from(Vec::<u8>::new())).unwrap();
        Ok((output, path(&at)))
    }

    async fn search_items(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        attributes: HashMap<String, String>,
    ) -> (Vec<Path>, Vec<Path>) {
        pause(&self.state).await;
        let query: BTreeMap<String, String> = attributes.into_iter().collect();
        let (found, other): (Vec<(bool, ItemKey)>, Vec<bool>) = {
            let mut state = self.state.lock().unwrap();
            state.calls.push(SecretCall::ServiceSearch(query.clone()));
            let other_locked = state.other_locked;
            (
                state
                    .items
                    .iter()
                    .filter(|item| matches(item, &query))
                    .map(|item| (item.locked, (item.label.clone(), item.attrs.clone())))
                    .collect(),
                state
                    .other_items
                    .iter()
                    .filter(|item| matches(item, &query))
                    .map(|item| other_locked || item.locked)
                    .collect(),
            )
        };
        let (mut unlocked, mut locked) = (Vec::new(), Vec::new());
        for (is_locked, key) in found {
            let at = new_item_path(server, &self.state, &self.shared, key).await;
            if is_locked {
                locked.push(at);
            } else {
                unlocked.push(at);
            }
        }
        for (n, is_locked) in other.into_iter().enumerate() {
            let at = format!("{OTHER_WALLET}/{n}");
            let other = OtherItem {
                state: self.state.clone(),
            };
            let _ = server.at(at.as_str(), other).await;
            let at = path(&at);
            if is_locked {
                locked.push(at);
            } else {
                unlocked.push(at);
            }
        }
        (unlocked, locked)
    }

    async fn read_alias(&self, name: String) -> Path {
        pause(&self.state).await;
        record(&self.state, SecretCall::ReadAlias(name.clone()));
        if name == "default" {
            path(KDEWALLET)
        } else {
            root()
        }
    }

    async fn unlock(&self, _objects: Vec<Path>) -> (Vec<Path>, Path) {
        pause(&self.state).await;
        record(&self.state, SecretCall::Unlock);
        (Vec::new(), root())
    }
}

struct Collection {
    state: Arc<Mutex<FakeSecrets>>,
    shared: Arc<Shared>,
}

#[zbus::interface(name = "org.freedesktop.Secret.Collection")]
impl Collection {
    /// This collection's own search (`ao`): its matching items, locked or not.
    async fn search_items(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        attributes: HashMap<String, String>,
    ) -> Vec<Path> {
        pause(&self.state).await;
        let query: BTreeMap<String, String> = attributes.into_iter().collect();
        let found: Vec<ItemKey> = {
            let mut state = self.state.lock().unwrap();
            state.calls.push(SecretCall::Search(query.clone()));
            state
                .items
                .iter()
                .filter(|item| matches(item, &query))
                .map(|item| (item.label.clone(), item.attrs.clone()))
                .collect()
        };
        let mut paths = Vec::new();
        for key in found {
            paths.push(new_item_path(server, &self.state, &self.shared, key).await);
        }
        paths
    }

    async fn create_item(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        properties: HashMap<String, OwnedValue>,
        secret: (Path, Vec<u8>, Vec<u8>, String),
        replace: bool,
    ) -> Result<(Path, Path), SecretError> {
        pause(&self.state).await;
        let label = properties
            .get("org.freedesktop.Secret.Item.Label")
            .and_then(|v| String::try_from(v.try_clone().ok()?).ok())
            .unwrap_or_default();
        let attrs: BTreeMap<String, String> = properties
            .get("org.freedesktop.Secret.Item.Attributes")
            .and_then(|v| HashMap::<String, String>::try_from(v.try_clone().ok()?).ok())
            .unwrap_or_default()
            .into_iter()
            .collect();
        let (session, _params, value, content_type) = secret;
        let (locked, prompt) = {
            let mut state = self.state.lock().unwrap();
            state.calls.push(SecretCall::Create {
                label: label.clone(),
                attrs: attrs.clone(),
                replace,
                content_type,
            });
            (state.collection_locked, state.prompt_on_create)
        };
        if locked {
            return Err(SecretError::IsLocked("collection locked".into()));
        }
        if !self
            .shared
            .sessions
            .lock()
            .unwrap()
            .contains(session.as_str())
        {
            return Err(SecretError::NoSession("no such session".into()));
        }
        if prompt {
            let prompt = new_prompt(server, &self.state, &self.shared).await;
            return Ok((root(), prompt));
        }
        {
            let mut state = self.state.lock().unwrap();
            let item = FakeItem {
                label: label.clone(),
                attrs: attrs.clone(),
                value,
                locked: false,
            };
            match state.items.iter().position(|i| replace && i.attrs == attrs) {
                Some(at) => state.items[at] = item,
                None => state.items.push(item),
            }
        }
        let at = new_item_path(server, &self.state, &self.shared, (label, attrs)).await;
        Ok((at, root()))
    }

    #[zbus(property)]
    async fn locked(&self) -> bool {
        pause(&self.state).await;
        self.state.lock().unwrap().collection_locked
    }
}

/// The second wallet: every call against it, or against a path below it, is recorded.
struct OtherWallet {
    state: Arc<Mutex<FakeSecrets>>,
}

impl OtherWallet {
    fn seen(&self, member: &str) {
        record(&self.state, SecretCall::OtherWallet(member.to_owned()));
    }
}

#[zbus::interface(name = "org.freedesktop.Secret.Collection")]
impl OtherWallet {
    async fn search_items(&self, _attributes: HashMap<String, String>) -> Vec<Path> {
        self.seen("SearchItems");
        Vec::new()
    }

    async fn create_item(
        &self,
        _properties: HashMap<String, OwnedValue>,
        _secret: (Path, Vec<u8>, Vec<u8>, String),
        _replace: bool,
    ) -> (Path, Path) {
        self.seen("CreateItem");
        (root(), root())
    }

    #[zbus(property)]
    async fn locked(&self) -> bool {
        self.seen("Locked");
        self.state.lock().unwrap().other_locked
    }
}

/// An item of the second wallet: every call is recorded and refused.
struct OtherItem {
    state: Arc<Mutex<FakeSecrets>>,
}

#[zbus::interface(name = "org.freedesktop.Secret.Item")]
impl OtherItem {
    async fn get_secret(
        &self,
        _session: Path,
    ) -> Result<(Path, Vec<u8>, Vec<u8>, String), SecretError> {
        record(&self.state, SecretCall::OtherWallet("GetSecret".into()));
        Err(SecretError::IsLocked("other wallet".into()))
    }

    async fn delete(&self) -> Result<Path, SecretError> {
        record(&self.state, SecretCall::OtherWallet("Delete".into()));
        Err(SecretError::IsLocked("other wallet".into()))
    }

    #[zbus(property)]
    async fn attributes(&self) -> HashMap<String, String> {
        record(&self.state, SecretCall::OtherWallet("Attributes".into()));
        HashMap::new()
    }

    #[zbus(property)]
    async fn locked(&self) -> bool {
        record(&self.state, SecretCall::OtherWallet("Locked".into()));
        true
    }
}

struct ItemObject {
    state: Arc<Mutex<FakeSecrets>>,
    shared: Arc<Shared>,
    key: ItemKey,
}

impl ItemObject {
    fn index(&self, state: &FakeSecrets) -> Result<usize, SecretError> {
        state
            .items
            .iter()
            .position(|i| i.label == self.key.0 && i.attrs == self.key.1)
            .ok_or_else(|| SecretError::NoSuchObject("no such item".into()))
    }
}

#[zbus::interface(name = "org.freedesktop.Secret.Item")]
impl ItemObject {
    async fn get_secret(
        &self,
        session: Path,
    ) -> Result<(Path, Vec<u8>, Vec<u8>, String), SecretError> {
        pause(&self.state).await;
        if !self
            .shared
            .sessions
            .lock()
            .unwrap()
            .contains(session.as_str())
        {
            return Err(SecretError::NoSession("no such session".into()));
        }
        let mut state = self.state.lock().unwrap();
        let at = self.index(&state)?;
        state.calls.push(SecretCall::GetSecret(at));
        if state.items[at].locked {
            return Err(SecretError::IsLocked("item locked".into()));
        }
        let value = state.items[at].value.clone();
        Ok((session, Vec::new(), value, "text/plain".into()))
    }

    async fn delete(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> Result<Path, SecretError> {
        pause(&self.state).await;
        let hook = {
            let mut state = self.state.lock().unwrap();
            let at = self.index(&state)?;
            state.calls.push(SecretCall::Delete(at));
            state.on_delete.take()
        };
        if let Some(hook) = hook {
            hook();
            let mut state = self.state.lock().unwrap();
            if state.on_delete.is_none() {
                state.on_delete = Some(hook);
            }
        }
        let prompt = self.state.lock().unwrap().prompt_on_delete;
        if prompt {
            return Ok(new_prompt(server, &self.state, &self.shared).await);
        }
        let mut state = self.state.lock().unwrap();
        if let Ok(at) = self.index(&state) {
            state.items.remove(at);
        }
        Ok(root())
    }

    #[zbus(property)]
    async fn attributes(&self) -> zbus::fdo::Result<HashMap<String, String>> {
        pause(&self.state).await;
        let state = self.state.lock().unwrap();
        let at = self
            .index(&state)
            .map_err(|_| zbus::fdo::Error::UnknownObject("no such item".into()))?;
        Ok(state.items[at]
            .attrs
            .iter()
            .filter(|(k, _)| !k.starts_with(SEARCH_AS))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect())
    }

    #[zbus(property)]
    async fn locked(&self) -> zbus::fdo::Result<bool> {
        pause(&self.state).await;
        let state = self.state.lock().unwrap();
        let at = self
            .index(&state)
            .map_err(|_| zbus::fdo::Error::UnknownObject("no such item".into()))?;
        Ok(state.items[at].locked)
    }
}

struct Session {
    state: Arc<Mutex<FakeSecrets>>,
    shared: Arc<Shared>,
}

#[zbus::interface(name = "org.freedesktop.Secret.Session")]
impl Session {
    async fn close(&self, #[zbus(header)] header: zbus::message::Header<'_>) {
        pause(&self.state).await;
        record(&self.state, SecretCall::CloseSession);
        if let Some(at) = header.path() {
            self.shared.sessions.lock().unwrap().remove(at.as_str());
        }
    }
}

struct Prompt {
    state: Arc<Mutex<FakeSecrets>>,
}

#[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    async fn prompt(&self, _window_id: String) {
        pause(&self.state).await;
        record(&self.state, SecretCall::Prompt);
    }

    async fn dismiss(&self) {
        pause(&self.state).await;
        record(&self.state, SecretCall::Prompt);
    }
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

        /// The text with each line's leading fmt timestamp removed (its microseconds can
        /// spell any digits). Only a token shaped like one is removed: a line that starts
        /// with anything else (a continuation line starting with a PIN) is kept whole.
        pub fn without_timestamps(&self) -> String {
            self.text()
                .lines()
                .map(strip_timestamp)
                .collect::<Vec<_>>()
                .join("\n")
        }
    }

    /// `text` with the private buses' random numbers masked, for a check that no digits of a
    /// secret were logged: every run of 32 or more lowercase hex digits (a bus GUID, which zbus
    /// traces in each handshake as `Reading OK <guid>` and in addresses as `guid=<guid>`)
    /// becomes `<guid>`, and this process's id in scratch paths (`lantern-bus-<pid>-<n>`)
    /// becomes `<pid>`.
    pub fn mask_bus_noise(text: &str) -> String {
        let pid = format!("-{}-", std::process::id());
        let text = text.replace(&pid, "-<pid>-");
        let mut out = String::with_capacity(text.len());
        let mut run = String::new();
        let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
        for c in text.chars().chain(std::iter::once('\n')) {
            if hex(c) {
                run.push(c);
                continue;
            }
            if run.len() >= 32 {
                out.push_str("<guid>");
            } else {
                out.push_str(&run);
            }
            run.clear();
            out.push(c);
        }
        out.pop();
        out
    }

    /// `line` without a leading `2026-11-23T10:00:00.123456Z ` token, if it has one.
    pub fn strip_timestamp(line: &str) -> &str {
        let Some((first, rest)) = line.split_once(' ') else {
            return line;
        };
        let shape = first.len() >= 20
            && first.ends_with('Z')
            && first.char_indices().all(|(i, c)| match i {
                4 | 7 => c == '-',
                10 => c == 'T',
                13 | 16 => c == ':',
                19 => c == '.' || c == 'Z',
                _ => c.is_ascii_digit() || (i == first.len() - 1 && c == 'Z'),
            });
        if shape {
            rest
        } else {
            line
        }
    }
}
