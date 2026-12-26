//! Item 48: lanternd's KWin script for agents' windows ([`lantern::agent_focus`]) against a
//! fake `org.kde.KWin` `/Scripting` on a private `dbus-daemon` (never the real session bus or
//! KWin): loaded once at the first agent open, served from lanternd's own bus name, loaded again
//! if KWin lost it, unloaded at stop; a refused load logs one warning and the window still
//! opens; only an agent's `lantern open` pid is listed, and only while it runs; never loaded
//! again after the stop; and the daemon's own shutdown ([`serve_with`]) unloads it.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{capture, scratch, Bus};
use futures_util::stream;
use lantern::adb::DeviceEvent;
use lantern::agent_focus::{self, AgentFocus, Connector};
use lantern::daemon::{ipc, serve_with, Parts, RetryPolicy};
use tokio::sync::oneshot;
use tokio::time::{timeout, Instant};
use zbus::object_server::ObjectServer;
use zbus::Connection;

const STEP: Duration = Duration::from_secs(10);

/// What the fake KWin does with `loadScript`.
#[derive(Clone, Copy, PartialEq)]
enum Load {
    Accept,
    /// KWin's "could not load" answer.
    Refuse,
}

#[derive(Default)]
struct Kwin {
    /// Every call: `"<member> <args…>"`.
    calls: Vec<String>,
    /// The script text at its load, and who loaded it.
    loaded_text: Option<String>,
    loaded_by: Option<String>,
    /// Whether the script counts as loaded (false again after a "KWin restart").
    loaded: bool,
    next_id: i32,
}

struct Scripting {
    kwin: Arc<Mutex<Kwin>>,
    load: Load,
}

#[zbus::interface(name = "org.kde.kwin.Scripting")]
impl Scripting {
    #[zbus(name = "loadScript")]
    async fn load_script(
        &self,
        path: String,
        name: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> i32 {
        let id = {
            let mut kwin = self.kwin.lock().unwrap();
            kwin.calls.push(format!("loadScript {path} {name}"));
            if self.load == Load::Refuse {
                return -1;
            }
            kwin.loaded_text = std::fs::read_to_string(&path).ok();
            kwin.loaded_by = header.sender().map(|s| s.to_string());
            kwin.loaded = true;
            kwin.next_id += 1;
            kwin.next_id
        };
        let script = Script {
            kwin: self.kwin.clone(),
            id,
        };
        server
            .at(format!("/Scripting/Script{id}"), script)
            .await
            .unwrap();
        id
    }

    #[zbus(name = "unloadScript")]
    fn unload_script(&self, name: String) -> bool {
        let mut kwin = self.kwin.lock().unwrap();
        kwin.calls.push(format!("unloadScript {name}"));
        std::mem::replace(&mut kwin.loaded, false)
    }

    #[zbus(name = "isScriptLoaded")]
    fn is_script_loaded(&self, name: String) -> bool {
        let mut kwin = self.kwin.lock().unwrap();
        kwin.calls.push(format!("isScriptLoaded {name}"));
        kwin.loaded
    }
}

struct Script {
    kwin: Arc<Mutex<Kwin>>,
    id: i32,
}

#[zbus::interface(name = "org.kde.kwin.Script")]
impl Script {
    #[zbus(name = "run")]
    fn run(&self) {
        self.kwin
            .lock()
            .unwrap()
            .calls
            .push(format!("run {}", self.id));
    }
}

/// Serves the fake KWin as `org.kde.KWin` on `bus`.
async fn serve_kwin(bus: &Bus, load: Load) -> (Connection, Arc<Mutex<Kwin>>) {
    let kwin = Arc::new(Mutex::new(Kwin::default()));
    let conn = bus.connect().await;
    conn.object_server()
        .at(
            "/Scripting",
            Scripting {
                kwin: kwin.clone(),
                load,
            },
        )
        .await
        .unwrap();
    conn.request_name("org.kde.KWin").await.unwrap();
    (conn, kwin)
}

fn connector(bus: &Bus) -> Connector {
    let address = bus.address.clone();
    Arc::new(move || {
        let address = address.clone();
        Box::pin(async move {
            zbus::connection::Builder::address(address.as_str())?
                .build()
                .await
        })
    })
}

fn calls(kwin: &Arc<Mutex<Kwin>>) -> Vec<String> {
    kwin.lock().unwrap().calls.clone()
}

/// `AgentPids(seen)` on lanternd's service, as the script calls it.
async fn agent_pids(client: &Connection, service: &str, seen: &str) -> (String, String) {
    let reply = timeout(
        STEP,
        client.call_method(
            Some(service),
            agent_focus::OBJECT_PATH,
            Some(agent_focus::INTERFACE),
            "AgentPids",
            &(seen,),
        ),
    )
    .await
    .expect("AgentPids answered in time")
    .unwrap();
    reply.body().deserialize().unwrap()
}

/// A command that writes its pid to `<dir>/pid` and runs until `<dir>/stop` exists (at most
/// 30 s, so a failed test leaves no process behind).
fn window_command(dir: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(format!(
            "echo $$ > '{0}/pid.tmp' && mv '{0}/pid.tmp' '{0}/pid'; i=0; \
             while [ ! -e '{0}/stop' ] && [ $i -lt 1500 ]; do sleep 0.02; i=$((i+1)); done",
            dir.display()
        ))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}

/// Ends [`window_command`]'s process when dropped (a failed assertion included).
struct Stop(PathBuf);

impl Drop for Stop {
    fn drop(&mut self) {
        let _ = std::fs::write(self.0.join("stop"), "");
    }
}

async fn wait_for_file(path: &Path) -> String {
    let deadline = Instant::now() + STEP;
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            return text.trim().to_owned();
        }
        assert!(
            Instant::now() < deadline,
            "{} never appeared",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn script_path(dir: &Path) -> PathBuf {
    dir.join(agent_focus::SCRIPT_FILE)
}

#[tokio::test]
async fn loaded_once_from_lanternds_name_and_unloaded_at_stop() {
    let bus = Bus::start();
    let (_kwin_conn, kwin) = serve_kwin(&bus, Load::Accept).await;
    let dir = scratch("focus");
    let focus = AgentFocus::new(dir.clone(), connector(&bus));
    // Two agent opens at once, then a third: one load.
    let (a, b) = tokio::join!(focus.ensure(), focus.ensure());
    assert!(a && b);
    assert!(focus.ensure().await);
    let name = agent_focus::SCRIPT_NAME;
    let file = script_path(&dir);
    assert_eq!(
        calls(&kwin),
        [
            // A script left by a lanternd that died is dropped first.
            format!("unloadScript {name}"),
            format!("loadScript {} {name}", file.display()),
            "run 1".to_owned(),
            format!("isScriptLoaded {name}"),
            format!("isScriptLoaded {name}"),
        ]
    );
    // The script calls back the connection that loaded it.
    let (text, by) = {
        let kwin = kwin.lock().unwrap();
        (
            kwin.loaded_text.clone().unwrap(),
            kwin.loaded_by.clone().unwrap(),
        )
    };
    assert!(!text.contains("@LANTERN_SERVICE@"));
    assert!(text.contains(&format!("var LANTERN_SERVICE = \"{by}\";")));
    assert_eq!(text, agent_focus::script_text(&by));
    focus.stop().await;
    assert_eq!(
        calls(&kwin).last().unwrap(),
        &format!("unloadScript {name}")
    );
    assert!(!file.exists(), "the script file is removed at stop");
    assert!(!kwin.lock().unwrap().loaded);
}

/// An agent open whose opener task was already spawned when lanternd stopped (Quit, SIGTERM)
/// reaches `ensure` after `stop`: it must not load the script again, which nothing would then
/// unload. The window still opens.
#[tokio::test]
async fn no_load_after_the_stop() {
    let bus = Bus::start();
    let (_kwin_conn, kwin) = serve_kwin(&bus, Load::Accept).await;
    // Loaded, then stopped.
    let dir = scratch("focus");
    let focus = AgentFocus::new(dir.clone(), connector(&bus));
    assert!(focus.ensure().await);
    focus.stop().await;
    let at_stop = calls(&kwin).len();
    assert!(!focus.ensure().await, "no script after the stop");
    let work = scratch("focus-win");
    std::fs::write(work.join("stop"), "").unwrap();
    timeout(
        STEP,
        agent_focus::open_window(window_command(&work), Some(&focus)),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(work.join("pid").exists(), "the window opened anyway");
    assert_eq!(calls(&kwin)[at_stop..], [] as [String; 0]);
    assert!(!kwin.lock().unwrap().loaded);
    assert!(!script_path(&dir).exists());
    // Stopped before any agent open.
    let idle = AgentFocus::new(scratch("focus"), connector(&bus));
    idle.stop().await;
    assert!(!idle.ensure().await);
    assert_eq!(calls(&kwin)[at_stop..], [] as [String; 0]);
    // A second stop has nothing to unload.
    focus.stop().await;
    assert_eq!(calls(&kwin)[at_stop..], [] as [String; 0]);
}

/// lanternd's shutdown: when [`serve_with`] ends (Quit, SIGINT, SIGTERM), the script an agent
/// open loaded is unloaded and its file removed.
#[tokio::test]
async fn the_daemons_shutdown_unloads_the_script() {
    let bus = Bus::start();
    let (_kwin_conn, kwin) = serve_kwin(&bus, Load::Accept).await;
    let rt = scratch("focus-rt");
    let listener = ipc::bind(&rt).unwrap();
    let focus = AgentFocus::new(rt.join("lantern"), connector(&bus));
    let (stop, stop_rx) = oneshot::channel::<()>();
    let daemon = tokio::spawn(serve_with(
        listener,
        Parts {
            agent_focus: Some(focus.clone()),
            ..Default::default()
        },
        None,
        stream::pending::<DeviceEvent>(),
        |_serial: String| async move { anyhow::bail!("no phone in this test") },
        async move {
            let _ = stop_rx.await;
            "test-stop"
        },
        RetryPolicy::default(),
    ));
    // An agent's open loads the script.
    assert!(focus.ensure().await);
    let file = script_path(&rt.join("lantern"));
    assert!(file.exists());
    let _ = stop.send(());
    timeout(STEP, daemon).await.unwrap().unwrap().unwrap();
    let name = agent_focus::SCRIPT_NAME;
    assert_eq!(
        calls(&kwin).last().unwrap(),
        &format!("unloadScript {name}")
    );
    assert!(!kwin.lock().unwrap().loaded, "KWin no longer runs it");
    assert!(!file.exists(), "the script file is removed at the shutdown");
}

#[tokio::test]
async fn stop_without_an_agent_open_never_calls_kwin() {
    let bus = Bus::start();
    let (_kwin_conn, kwin) = serve_kwin(&bus, Load::Accept).await;
    let dir = scratch("focus");
    let focus = AgentFocus::new(dir.clone(), connector(&bus));
    focus.stop().await;
    assert_eq!(calls(&kwin), Vec::<String>::new());
}

#[tokio::test]
async fn a_script_kwin_lost_is_loaded_again() {
    let bus = Bus::start();
    let (_kwin_conn, kwin) = serve_kwin(&bus, Load::Accept).await;
    let dir = scratch("focus");
    let focus = AgentFocus::new(dir.clone(), connector(&bus));
    assert!(focus.ensure().await);
    // KWin restarted: its scripts are gone.
    kwin.lock().unwrap().loaded = false;
    assert!(focus.ensure().await);
    let loads = calls(&kwin)
        .iter()
        .filter(|c| c.starts_with("loadScript"))
        .count();
    assert_eq!(loads, 2);
    assert_eq!(calls(&kwin).last().unwrap(), "run 2");
    focus.stop().await;
}

#[tokio::test]
async fn agent_pids_answers_at_once_then_on_change() {
    let bus = Bus::start();
    let (_kwin_conn, kwin) = serve_kwin(&bus, Load::Accept).await;
    let dir = scratch("focus");
    let focus = AgentFocus::new(dir.clone(), connector(&bus)).with_hold(Duration::from_millis(300));
    assert!(focus.ensure().await);
    let service = kwin.lock().unwrap().loaded_by.clone().unwrap();
    let client = bus.connect().await;
    // A new poll ("" seen) answers at once.
    let (first, pids) = agent_pids(&client, &service, "").await;
    assert_eq!(pids, "");
    // An unchanged list is held for the hold, then answered unchanged.
    let start = Instant::now();
    assert_eq!(
        agent_pids(&client, &service, &first).await,
        (first.clone(), String::new())
    );
    assert!(
        start.elapsed() >= Duration::from_millis(250),
        "the poll was held"
    );
    // A held poll answers as soon as a pid is listed.
    let held = {
        let (client, service, first) = (client.clone(), service.clone(), first.clone());
        tokio::spawn(async move { agent_pids(&client, &service, &first).await })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    let guard = focus.register(4242);
    let (second, pids) = timeout(Duration::from_millis(250), held)
        .await
        .expect("answered on the change, not at the hold's end")
        .unwrap();
    assert_ne!(second, first);
    assert_eq!(pids, "4242");
    let other = focus.register(77);
    let (third, pids) = agent_pids(&client, &service, &second).await;
    assert_eq!(pids, "77,4242");
    drop(guard);
    drop(other);
    let (_, pids) = agent_pids(&client, &service, &third).await;
    assert_eq!(pids, "");
    focus.stop().await;
}

#[tokio::test]
async fn an_agent_window_is_listed_while_it_runs() {
    let bus = Bus::start();
    let (_kwin_conn, kwin) = serve_kwin(&bus, Load::Accept).await;
    let dir = scratch("focus");
    let focus = AgentFocus::new(dir.clone(), connector(&bus)).with_hold(Duration::from_millis(100));
    let work = scratch("focus-win");
    let _stop = Stop(work.clone());
    let open = {
        let (focus, command) = (focus.clone(), window_command(&work));
        tokio::spawn(async move { agent_focus::open_window(command, Some(&focus)).await })
    };
    let pid = wait_for_file(&work.join("pid")).await;
    let service = kwin
        .lock()
        .unwrap()
        .loaded_by
        .clone()
        .expect("loaded before the spawn");
    let client = bus.connect().await;
    let (generation, pids) = agent_pids(&client, &service, "").await;
    assert_eq!(pids, pid);
    std::fs::write(work.join("stop"), "").unwrap();
    timeout(STEP, open).await.unwrap().unwrap().unwrap();
    let (_, pids) = agent_pids(&client, &service, &generation).await;
    assert_eq!(pids, "", "forgotten when the window process ends");
    focus.stop().await;
}

#[tokio::test]
async fn his_open_never_touches_kwin() {
    let bus = Bus::start();
    let (_kwin_conn, kwin) = serve_kwin(&bus, Load::Accept).await;
    let work = scratch("focus-win");
    std::fs::write(work.join("stop"), "").unwrap();
    timeout(STEP, agent_focus::open_window(window_command(&work), None))
        .await
        .unwrap()
        .unwrap();
    assert!(work.join("pid").exists(), "the window opened");
    assert_eq!(calls(&kwin), Vec::<String>::new());
}

/// A refused load (or no KWin at all): one warning for the run, and every agent window still
/// opens.
fn refused(kwin_answers: Option<Load>) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let capture = capture::start();
    rt.block_on(async {
        let bus = Bus::start();
        let _kwin = match kwin_answers {
            Some(load) => Some(serve_kwin(&bus, load).await),
            None => None,
        };
        let dir = scratch("focus");
        let focus = AgentFocus::new(dir.clone(), connector(&bus));
        for _ in 0..2 {
            let work = scratch("focus-win");
            std::fs::write(work.join("stop"), "").unwrap();
            timeout(
                STEP,
                agent_focus::open_window(window_command(&work), Some(&focus)),
            )
            .await
            .unwrap()
            .unwrap();
            assert!(work.join("pid").exists(), "the window opened anyway");
        }
        assert!(!script_path(&dir).exists(), "no script file is left behind");
        focus.stop().await;
    });
    let log = capture.log.clone();
    drop(capture);
    assert_eq!(
        log.count("WARN", "Lantern's KWin script is not loaded"),
        1,
        "{}",
        log.text()
    );
}

#[test]
fn a_refused_load_warns_once_and_the_window_still_opens() {
    refused(Some(Load::Refuse));
}

#[test]
fn no_kwin_warns_once_and_the_window_still_opens() {
    refused(None);
}
