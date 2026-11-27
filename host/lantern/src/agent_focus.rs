//! Item 48: a window an agent opened (`open_app`) must not take KWin's keyboard focus. KWin
//! (focus stealing prevention "Low", Plasma's default) activates every new window, with or
//! without an activation token, so leaving the token out is not enough.
//!
//! lanternd loads Lantern's KWin script (`assets/kwin-agent-focus.js`) over KWin's
//! `org.kde.KWin /Scripting` D-Bus API at the first agent open and unloads it when it stops: no
//! KWin configuration is written. The script hands focus back to the window that had it, in the
//! same KWin call that activated the new one, for windows whose process id lanternd lists here
//! (`dev.lantern.AgentFocus.AgentPids`, a long poll on lanternd's own bus connection). Only an
//! agent's `lantern open` is listed, from its spawn until it exits ([`open_window`]).
//!
//! The mechanism never blocks an open: a failed load (no KWin, D-Bus refused) logs one warning
//! for the run, and the window opens as before (it may then take focus).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use futures_util::future::BoxFuture;
use tokio::sync::watch;
use zbus::Connection;

/// The script's name in KWin (`loadScript`/`unloadScript`/`isScriptLoaded`).
pub const SCRIPT_NAME: &str = "lantern-agent-focus";
/// The script file lanternd writes (in its runtime dir) for KWin to load.
pub const SCRIPT_FILE: &str = "kwin-agent-focus.js";
/// Where lanternd serves [`INTERFACE`] on its connection.
pub const OBJECT_PATH: &str = "/dev/lantern/AgentFocus";
pub const INTERFACE: &str = "dev.lantern.AgentFocus";
/// How long `AgentPids` holds a poll whose list hasn't changed (the script's watchdog is 30 s;
/// D-Bus's default call timeout 25 s).
pub const HOLD: Duration = Duration::from_secs(20);

/// The script text; [`PLACEHOLDER`] becomes lanternd's bus name.
const SCRIPT: &str = include_str!("../assets/kwin-agent-focus.js");
const PLACEHOLDER: &str = "@LANTERN_SERVICE@";
const KWIN: &str = "org.kde.KWin";
const SCRIPTING_PATH: &str = "/Scripting";
const SCRIPTING: &str = "org.kde.kwin.Scripting";
const SCRIPT_INTERFACE: &str = "org.kde.kwin.Script";
/// How long loading (connect, serve, three KWin calls) or one later KWin call may take.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Makes the session bus connection the script calls back (production: the session bus).
pub type Connector = Arc<dyn Fn() -> BoxFuture<'static, zbus::Result<Connection>> + Send + Sync>;

/// The script as KWin gets it: calling back `service` (lanternd's unique bus name).
pub fn script_text(service: &str) -> String {
    SCRIPT.replace(PLACEHOLDER, service)
}

/// The agents' window processes, and a generation bumped at each change (from 1, so a fresh
/// poll's "" never matches).
#[derive(Clone)]
struct Listing {
    generation: u64,
    pids: BTreeSet<u32>,
}

impl Listing {
    fn joined(&self) -> String {
        let pids: Vec<String> = self.pids.iter().map(u32::to_string).collect();
        pids.join(",")
    }
}

/// `dev.lantern.AgentFocus` on lanternd's connection.
struct Service {
    listing: watch::Receiver<Listing>,
    hold: Duration,
}

#[zbus::interface(name = "dev.lantern.AgentFocus")]
impl Service {
    /// The agents' window pids, comma-separated, with their generation. A poll whose `seen`
    /// generation is current is held until the list changes or [`HOLD`] ends. Strings both ways:
    /// a KWin script's numbers don't have a fixed D-Bus type.
    #[zbus(name = "AgentPids")]
    async fn agent_pids(&self, seen: String) -> (String, String) {
        let mut listing = self.listing.clone();
        if listing.borrow_and_update().generation.to_string() == seen {
            let _ = tokio::time::timeout(self.hold, listing.changed()).await;
        }
        let now = listing.borrow();
        (now.generation.to_string(), now.joined())
    }
}

enum State {
    /// No agent open yet.
    Idle,
    Loaded {
        conn: Connection,
        file: PathBuf,
    },
    /// The load failed (warned once): agents' windows open without the script for this run.
    /// A connection that had loaded it is kept, so the stop still unloads what KWin may run.
    Failed(Option<Connection>),
    /// lanternd stopped: an agent's open still in flight (spawned before Quit or a signal)
    /// opens its window without the script, which nothing would unload any more. No warning.
    Stopped,
}

struct Inner {
    dir: PathBuf,
    connect: Connector,
    hold: Duration,
    listing: watch::Sender<Listing>,
    state: tokio::sync::Mutex<State>,
}

/// lanternd's handle on its KWin script and the agents' window list.
#[derive(Clone)]
pub struct AgentFocus(Arc<Inner>);

/// Lists one agent window's pid until dropped.
pub struct Listed {
    focus: AgentFocus,
    pid: u32,
}

impl Drop for Listed {
    fn drop(&mut self) {
        let pid = self.pid;
        self.focus.0.listing.send_modify(|listing| {
            if listing.pids.remove(&pid) {
                listing.generation += 1;
            }
        });
    }
}

impl AgentFocus {
    /// The script file goes into `dir` (lanternd's runtime dir); `connect` makes the bus
    /// connection, at the first agent open.
    pub fn new(dir: PathBuf, connect: Connector) -> Self {
        let (listing, _) = watch::channel(Listing {
            generation: 1,
            pids: BTreeSet::new(),
        });
        AgentFocus(Arc::new(Inner {
            dir,
            connect,
            hold: HOLD,
            listing,
            state: tokio::sync::Mutex::new(State::Idle),
        }))
    }

    /// On the desktop session bus.
    pub fn session(dir: PathBuf) -> Self {
        Self::new(dir, Arc::new(|| Box::pin(Connection::session())))
    }

    /// With a shorter poll hold (tests). Only before the first [`AgentFocus::ensure`].
    pub fn with_hold(self, hold: Duration) -> Self {
        let inner =
            Arc::try_unwrap(self.0).unwrap_or_else(|_| panic!("with_hold on a shared AgentFocus"));
        AgentFocus(Arc::new(Inner { hold, ..inner }))
    }

    /// Makes sure KWin runs the script before an agent's window is spawned: loads it at the
    /// first call, and again if KWin lost it (a KWin restart). Whether it runs. A failure logs
    /// one warning for the run and is never retried.
    pub async fn ensure(&self) -> bool {
        let mut state = self.0.state.lock().await;
        let result: Result<()> = match &*state {
            State::Failed(_) | State::Stopped => return false,
            State::Loaded { conn, file } => {
                match tokio::time::timeout(TIMEOUT, is_loaded(conn)).await {
                    Ok(Ok(true)) => return true,
                    Ok(Ok(false)) => {
                        tracing::info!("KWin lost Lantern's script; loading it again");
                        match tokio::time::timeout(TIMEOUT, load_script(conn, file)).await {
                            Ok(Ok(())) => return true,
                            Ok(Err(error)) => Err(error),
                            Err(_) => Err(anyhow::anyhow!("KWin did not answer in {TIMEOUT:?}")),
                        }
                    }
                    Ok(Err(error)) => Err(error),
                    Err(_) => Err(anyhow::anyhow!("KWin did not answer in {TIMEOUT:?}")),
                }
            }
            State::Idle => match tokio::time::timeout(TIMEOUT, self.load()).await {
                Ok(Ok(loaded)) => {
                    *state = loaded;
                    tracing::info!("Lantern's KWin script loaded: agents' windows keep focus off");
                    return true;
                }
                Ok(Err(error)) => Err(error),
                Err(_) => Err(anyhow::anyhow!("KWin did not answer in {TIMEOUT:?}")),
            },
        };
        if let Err(error) = result {
            tracing::warn!(
                error = format!("{error:#}"),
                "Lantern's KWin script is not loaded; an agent's window may take keyboard focus"
            );
        }
        let conn = match std::mem::replace(&mut *state, State::Failed(None)) {
            State::Loaded { conn, file } => {
                let _ = std::fs::remove_file(file);
                Some(conn)
            }
            _ => None,
        };
        *state = State::Failed(conn);
        false
    }

    /// Connects, serves the pid list, writes the script and has KWin run it.
    async fn load(&self) -> Result<State> {
        let conn = (self.0.connect)()
            .await
            .context("connect to the session bus")?;
        conn.object_server()
            .at(
                OBJECT_PATH,
                Service {
                    listing: self.0.listing.subscribe(),
                    hold: self.0.hold,
                },
            )
            .await
            .context("serve the agents' window list")?;
        let service = conn
            .unique_name()
            .context("no unique bus name")?
            .to_string();
        let file = self.0.dir.join(SCRIPT_FILE);
        write_script(&file, &script_text(&service))?;
        if let Err(error) = load_script(&conn, &file).await {
            // Best effort: a script KWin loaded but didn't run goes too.
            let _ = unload(&conn).await;
            let _ = std::fs::remove_file(&file);
            return Err(error);
        }
        Ok(State::Loaded { conn, file })
    }

    /// Lists `pid` (an agent's `lantern open`) until the guard drops.
    pub fn register(&self, pid: u32) -> Listed {
        self.0.listing.send_modify(|listing| {
            if listing.pids.insert(pid) {
                listing.generation += 1;
            }
        });
        Listed {
            focus: self.clone(),
            pid,
        }
    }

    /// Whether `pid` is listed: an agent's `lantern open` lanternd spawned, still running (the
    /// hub's test for "this window connection is an agent's window", fix 4 round 1).
    pub fn listed(&self, pid: u32) -> bool {
        self.0.listing.borrow().pids.contains(&pid)
    }

    /// lanternd stops: KWin unloads the script and its file is removed. Nothing to do if no
    /// agent opened a window in this run. Later [`AgentFocus::ensure`] calls never load it.
    pub async fn stop(&self) {
        let mut state = self.0.state.lock().await;
        let (conn, file) = match std::mem::replace(&mut *state, State::Stopped) {
            State::Loaded { conn, file } => (conn, Some(file)),
            State::Failed(Some(conn)) => (conn, None),
            State::Idle | State::Failed(None) | State::Stopped => return,
        };
        match tokio::time::timeout(TIMEOUT, unload(&conn)).await {
            Ok(Ok(_)) => tracing::info!("Lantern's KWin script unloaded"),
            Ok(Err(error)) => tracing::warn!(
                error = format!("{error:#}"),
                "could not unload Lantern's KWin script"
            ),
            Err(_) => tracing::warn!("KWin did not unload Lantern's script in time"),
        }
        if let Some(file) = file {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Spawns a window process and waits for it. For an agent's (`agent` set), the script is
/// loaded first and the process's pid listed while it runs; its failure never stops the spawn.
pub async fn open_window(
    command: std::process::Command,
    agent: Option<&AgentFocus>,
) -> std::io::Result<()> {
    if let Some(focus) = agent {
        focus.ensure().await;
    }
    let mut child = tokio::process::Command::from(command)
        .kill_on_drop(false)
        .spawn()?;
    let _listed = agent.and_then(|focus| child.id().map(|pid| focus.register(pid)));
    child.wait().await?;
    Ok(())
}

fn write_script(file: &Path, text: &str) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(file)
        .with_context(|| format!("write {}", file.display()))?;
    std::io::Write::write_all(&mut out, text.as_bytes())
        .with_context(|| format!("write {}", file.display()))
}

async fn call<B, R>(
    conn: &Connection,
    path: &str,
    interface: &str,
    method: &str,
    body: &B,
) -> Result<R>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    let reply = conn
        .call_method(Some(KWIN), path, Some(interface), method, body)
        .await
        .with_context(|| format!("KWin {method}"))?;
    reply
        .body()
        .deserialize()
        .with_context(|| format!("KWin {method} reply"))
}

/// Drops a script of that name (one a lanternd that died left), then loads and runs ours.
async fn load_script(conn: &Connection, file: &Path) -> Result<()> {
    unload(conn).await?;
    let path = file.to_str().context("script path is not UTF-8")?;
    let id: i32 = call(
        conn,
        SCRIPTING_PATH,
        SCRIPTING,
        "loadScript",
        &(path, SCRIPT_NAME),
    )
    .await?;
    if id < 0 {
        bail!("KWin refused the script ({id})");
    }
    let script = format!("{SCRIPTING_PATH}/Script{id}");
    let () = call(conn, &script, SCRIPT_INTERFACE, "run", &()).await?;
    Ok(())
}

async fn unload(conn: &Connection) -> Result<bool> {
    call(
        conn,
        SCRIPTING_PATH,
        SCRIPTING,
        "unloadScript",
        &(SCRIPT_NAME,),
    )
    .await
}

async fn is_loaded(conn: &Connection) -> Result<bool> {
    call(
        conn,
        SCRIPTING_PATH,
        SCRIPTING,
        "isScriptLoaded",
        &(SCRIPT_NAME,),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_calls_back_the_given_name_only() {
        let text = script_text(":1.42");
        assert!(text.contains("var LANTERN_SERVICE = \":1.42\";"));
        assert!(!text.contains(PLACEHOLDER));
        assert!(text.contains(&format!("var LANTERN_PATH = \"{OBJECT_PATH}\";")));
        assert!(text.contains(&format!("var LANTERN_INTERFACE = \"{INTERFACE}\";")));
        assert!(text.contains("\"AgentPids\""));
    }

    #[test]
    fn listing_is_sorted_and_comma_separated() {
        let listing = Listing {
            generation: 3,
            pids: [4242, 77, 1000].into_iter().collect(),
        };
        assert_eq!(listing.joined(), "77,1000,4242");
    }
}
