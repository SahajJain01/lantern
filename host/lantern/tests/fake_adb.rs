//! Runs the real `session::start` against a recording fake `adb` executable, to prove that a
//! cancelled start (SIGINT / Offline drops the future) kills the helper and removes the forward,
//! and that every adb call is bounded.
//!
//! The fake scripts are written once per process (under a `OnceLock`, before any test spawns
//! anything) into a shared directory; each test gets its own directory holding a *symlink* to
//! the script plus its data files, which the script finds via `dirname "$0"`. So no test ever
//! has an executable open for writing while another thread forks: a fork that inherits such an
//! fd makes the exec fail with ETXTBSY.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use lantern::adb::Adb;
use lantern::daemon::session::{start, start_with_companion, wait_for_previous_helpers, HelloOpts};
use tokio::time::Instant;

/// The main fake. Per-test files (all in the symlink's directory): `calls.log` (every
/// invocation's args), `helper.pid` (pid of the fake helper), `forwards` (`forward --list`
/// output), `forward_delay` (seconds `forward` sleeps), `forward_port` (the port `forward tcp:0`
/// prints, as adb does; a free port by default), `helpers` (pids `pgrep` reports) and
/// `polls` (after that many `pgrep`s the helpers are gone; absent = never).
///
/// Phone name files: `device_name` (`settings get global device_name`; absent = `null`) and
/// `prop_<name>` (`getprop <name>`; absent = empty).
///
/// Companion / undo-setup files: `pm_path` (`pm path` output; absent = not installed, exit 1),
/// `apk_sha` (`sha256sum` output for a `/data/app/` path), `jar_sha` (`sha256sum` output for
/// any other path; absent = exit 1), `install_results` (one line consumed per `pm install`:
/// printed, exit 0 only for `Success`; absent = `Success`), `install_hold` (while present, `pm
/// install` waits), `uninstall_fail` (present = `pm uninstall` fails) and `forget_fail`
/// (present = the helper's `--forget` fails).
///
/// Notification access files: `listeners` (what `settings --user 0 get secure
/// enabled_notification_listeners` prints; absent = `null`), `listener_lag` (how many more reads
/// still print the list as it was before the last `cmd notification` call), `settings_fail`
/// (present = that read fails), `allow_fail` / `disallow_fail` (present = `cmd notification
/// allow_listener` / `disallow_listener` prints `Error: synthetic failure` and exits 1),
/// `allow_hang` / `disallow_hang` (present = that call hangs, changing nothing) and
/// `record_path` (a file `allow_listener` copies to `record_at_allow` before it changes
/// anything). Each successful call adds or removes Lantern's entry (full form) in `listeners`,
/// keeping the other entries in order.
const ADB_SCRIPT: &str = r#"#!/bin/sh
d=$(dirname "$0")
printf '%s\n' "$*" >> "$d/calls.log"
shift 2
case "$1" in
  shell)
    case "$2" in
      sha256sum)
        case "$3" in
          /data/app/*) cat "$d/apk_sha" 2>/dev/null || exit 1 ;;
          *) cat "$d/jar_sha" 2>/dev/null || exit 1 ;;
        esac
        exit 0 ;;
      pm)
        case "$3" in
          path) cat "$d/pm_path" 2>/dev/null || exit 1; exit 0 ;;
          install)
            while [ -f "$d/install_hold" ]; do sleep 0.02; done
            if [ -s "$d/install_results" ]; then
              r=$(head -n 1 "$d/install_results")
              tail -n +2 "$d/install_results" > "$d/install_results.tmp"
              mv "$d/install_results.tmp" "$d/install_results"
            else
              r=Success
            fi
            echo "$r"
            [ "$r" = Success ] && exit 0
            exit 1 ;;
          uninstall)
            if [ -f "$d/uninstall_fail" ]; then echo 'Failure [DELETE_FAILED_INTERNAL_ERROR]'; exit 1; fi
            rm -f "$d/pm_path"
            echo Success; exit 0 ;;
        esac
        exit 0 ;;
      settings)
        if [ "$3 $4 $5 $6" = "--user 0 get secure" ]; then
          if [ -f "$d/settings_fail" ]; then echo 'error: closed' >&2; exit 1; fi
          lag=$(cat "$d/listener_lag" 2>/dev/null || echo 0)
          if [ "$lag" -gt 0 ] && [ -f "$d/listeners_old" ]; then
            echo $((lag - 1)) > "$d/listener_lag"
            cat "$d/listeners_old"; exit 0
          fi
          cat "$d/listeners" 2>/dev/null || echo null; exit 0
        fi
        cat "$d/device_name" 2>/dev/null || echo null; exit 0 ;;
      cmd)
        case "$4" in allow_listener|disallow_listener) ;; *) exit 0 ;; esac
        if [ -f "$d/${4%_listener}_hang" ]; then exec sleep 30; fi
        if [ -f "$d/${4%_listener}_fail" ]; then echo 'Error: synthetic failure'; exit 1; fi
        if [ "$4" = allow_listener ] && [ -f "$d/record_path" ]; then
          cp "$(cat "$d/record_path")" "$d/record_at_allow"
        fi
        old=$(cat "$d/listeners" 2>/dev/null || echo null)
        printf '%s\n' "$old" > "$d/listeners_old"
        rest=$(printf '%s\n' "$old" | tr ':' '\n' | grep -v -x -e null -e '' \
          -e dev.lantern.companion/dev.lantern.companion.Notifs -e dev.lantern.companion/.Notifs \
          | paste -s -d : -)
        full=dev.lantern.companion/dev.lantern.companion.Notifs
        if [ "$4" = allow_listener ]; then
          if [ -n "$rest" ]; then rest="$rest:$full"; else rest=$full; fi
        fi
        printf '%s\n' "$rest" > "$d/listeners"
        exit 0 ;;
      getprop) cat "$d/prop_$3" 2>/dev/null; exit 0 ;;
      *--forget*)
        if [ -f "$d/forget_fail" ]; then echo 'forget failed: boom' >&2; exit 1; fi
        echo 'forgot journal=restored'; exit 0 ;;
      pgrep*)
        if [ -f "$d/helpers" ]; then
          cat "$d/helpers"
          if [ -f "$d/polls" ]; then
            n=$(cat "$d/polls")
            if [ "$n" -le 1 ]; then rm -f "$d/helpers"; else echo $((n - 1)) > "$d/polls"; fi
          fi
        fi
        exit 0 ;;
      kill*) rm -f "$d/helpers"; exit 0 ;;
      CLASSPATH=*)
        name=$(printf '%s\n' "$2" | awk '{print $(NF-1)}')
        echo $$ > "$d/helper.pid"
        echo "listening $name"
        exec sleep 1000 ;;
    esac
    exit 0 ;;
  push) exit 0 ;;
  forward)
    if [ "$2" = --list ]; then cat "$d/forwards" 2>/dev/null; exit 0; fi
    if [ "$2" != --remove ]; then sleep "$(cat "$d/forward_delay" 2>/dev/null || echo 0)"; fi
    if [ "$2" = tcp:0 ]; then cat "$d/forward_port"; echo; fi
    exit 0 ;;
esac
exit 0
"#;

/// A flapping `adb track-devices`: prints one list and exits at once.
const FLAP_SCRIPT: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$(dirname "$0")/calls.log"
printf '000bdev\tdevice\n'
exit 0
"#;

/// An adb that hangs: records its pid, then becomes `sleep` (so killing it leaves nothing).
const HANG_SCRIPT: &str = r#"#!/bin/sh
echo $$ > "$(dirname "$0")/hang.pid"
exec sleep 30
"#;

/// `adb devices` answering one phone.
const DEVICES_SCRIPT: &str = r#"#!/bin/sh
[ "$1" = devices ] || exit 1
printf 'List of devices attached\nS1\tdevice\n'
"#;

/// The shared script directory, created (scripts written, closed and renamed into place) on
/// first use. Every test calls this before spawning anything, and `get_or_init` blocks the
/// others until it is done, so no fork in this process can inherit a script's write fd.
fn scripts() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        use std::hash::{Hash, Hasher};
        use std::os::unix::fs::PermissionsExt;
        // Keyed by content, so runs share one directory and nothing accumulates in $TMPDIR.
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (ADB_SCRIPT, FLAP_SCRIPT, HANG_SCRIPT, DEVICES_SCRIPT).hash(&mut hasher);
        let dir =
            std::env::temp_dir().join(format!("lantern-fake-adb-bin-{:016x}", hasher.finish()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, body) in [
            ("adb", ADB_SCRIPT),
            ("adb-flap", FLAP_SCRIPT),
            ("adb-hang", HANG_SCRIPT),
            ("adb-devices", DEVICES_SCRIPT),
        ] {
            let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
            std::fs::write(&tmp, body).unwrap();
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::rename(&tmp, dir.join(name)).unwrap();
        }
        dir
    })
}

struct FakeAdb {
    dir: PathBuf,
    program: PathBuf,
    log: PathBuf,
    pidfile: PathBuf,
}

impl FakeAdb {
    /// `forward_delay` makes `adb forward` sleep that long (seconds) before succeeding.
    fn new(tag: &str, forward_delay: &str) -> Self {
        Self::with_script(tag, "adb", forward_delay)
    }

    fn with_script(tag: &str, script: &str, forward_delay: &str) -> Self {
        let shared = scripts();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "lantern-fake-adb-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("adb");
        std::os::unix::fs::symlink(shared.join(script), &program).unwrap();
        std::fs::write(dir.join("forward_delay"), forward_delay).unwrap();
        // A port nothing listens on (as adb's choice would be, with no helper behind it).
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        std::fs::write(dir.join("forward_port"), port.to_string()).unwrap();
        Self {
            log: dir.join("calls.log"),
            pidfile: dir.join("helper.pid"),
            dir,
            program,
        }
    }

    fn adb(&self) -> Adb {
        Adb::with_program(&self.program, "fake-serial")
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn helper_pid(&self) -> u32 {
        std::fs::read_to_string(&self.pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }
}

impl Drop for FakeAdb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Alive = exists and is not a zombie awaiting reaping.
fn process_alive(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            let state = stat.rsplit(')').next().unwrap_or("").trim_start();
            !state.starts_with('Z')
        }
        Err(_) => false,
    }
}

async fn wait_dead(pid: u32) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while process_alive(pid) {
        assert!(Instant::now() < deadline, "helper pid {pid} still alive");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

impl FakeAdb {
    /// `tcp:<port>` of the forward adb reported creating (`forward tcp:0`); panics if `start`
    /// never asked for one.
    fn forward_port(&self, calls: &[String]) -> String {
        assert!(
            calls
                .iter()
                .any(|c| c.starts_with("-s fake-serial forward tcp:0 ")),
            "forward was never created: {calls:#?}"
        );
        let port = std::fs::read_to_string(self.dir.join("forward_port")).unwrap();
        format!("tcp:{}", port.trim())
    }
}

fn has_forward(calls: &[String]) -> bool {
    calls
        .iter()
        .any(|c| c.starts_with("-s fake-serial forward tcp:"))
}

/// Drives `start` until the fake has logged the `adb forward` call (plus `grace`), then drops
/// the future, as SIGINT or an Offline would. Panics if start finishes first.
async fn cancel_start_after_forward(fake: &FakeAdb, grace: Duration) {
    let adb = fake.adb();
    let fut = start(&adb, HelloOpts::default());
    tokio::pin!(fut);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        tokio::select! {
            result = &mut fut => panic!("start finished before cancel: ok={}", result.is_ok()),
            _ = tokio::time::sleep(Duration::from_millis(10)) => {
                if has_forward(&fake.calls()) {
                    break;
                }
                assert!(Instant::now() < deadline, "start never reached adb forward");
            }
        }
    }
    tokio::select! {
        result = &mut fut => panic!("start finished before cancel: ok={}", result.is_ok()),
        _ = tokio::time::sleep(grace) => {}
    }
}

#[tokio::test]
async fn cancelled_start_removes_forward_and_kills_helper() {
    let fake = FakeAdb::new("connect", "0");
    // Nothing listens behind the fake forward, so start() sits in its 3 s connect-retry loop;
    // cancel it there (shortly after the forward call), as SIGINT would.
    cancel_start_after_forward(&fake, Duration::from_millis(200)).await;
    let calls = fake.calls();
    let port = fake.forward_port(&calls);
    assert!(
        calls.contains(&format!("-s fake-serial forward --remove {port}")),
        "forward not removed after cancel: {calls:#?}"
    );
    wait_dead(fake.helper_pid()).await;
}

/// Cancelled mid-`adb forward tcp:0`, the port adb chose is unknown: nothing is removed by
/// port (the next start's stale-forward sweep takes it), and the helper still dies.
#[tokio::test]
async fn cancel_while_adb_forward_runs_kills_the_helper() {
    let fake = FakeAdb::new("forwarding", "30");
    // The fake logs the call before sleeping 30 s, so this cancels mid-`adb forward`.
    cancel_start_after_forward(&fake, Duration::ZERO).await;
    let calls = fake.calls();
    assert!(
        !calls.iter().any(|c| c.contains("forward --remove tcp:")),
        "removed a port adb never reported: {calls:#?}"
    );
    wait_dead(fake.helper_pid()).await;
}

#[tokio::test]
async fn failed_start_cleans_up_too() {
    let fake = FakeAdb::new("fail", "0");
    let t0 = Instant::now();
    let error = start(&fake.adb(), HelloOpts::default())
        .await
        .err()
        .expect("no helper behind the forward");
    assert!(
        format!("{error:#}").contains("connect to helper"),
        "unexpected error: {error:#}"
    );
    assert!(t0.elapsed() < Duration::from_secs(5));
    let calls = fake.calls();
    let port = fake.forward_port(&calls);
    assert!(calls.contains(&format!("-s fake-serial forward --remove {port}")));
    wait_dead(fake.helper_pid()).await;
}

/// A SIGKILLed daemon cannot remove its forward; the next session start must remove every
/// `localabstract:lantern-*` forward of its own serial (and nothing else) before adding its own.
#[tokio::test]
async fn start_removes_stale_lantern_forwards_of_its_serial() {
    let fake = FakeAdb::new("stale", "0");
    std::fs::write(
        fake.dir.join("forwards"),
        "fake-serial tcp:1111 localabstract:lantern-0badf00d\n\
         other-serial tcp:2222 localabstract:lantern-12345678\n\
         fake-serial tcp:3333 localabstract:scrcpy\n\
         fake-serial tcp:4444 localabstract:lantern-feedface\n",
    )
    .unwrap();
    let _ = start(&fake.adb(), HelloOpts::default()).await;
    let calls = fake.calls();
    let pos = |needle: &str| calls.iter().position(|c| c == needle);
    let stale_1 = pos("-s fake-serial forward --remove tcp:1111");
    let stale_4 = pos("-s fake-serial forward --remove tcp:4444");
    assert!(
        stale_1.is_some() && stale_4.is_some(),
        "stale forwards kept: {calls:#?}"
    );
    for kept in ["tcp:2222", "tcp:3333"] {
        assert!(
            !calls
                .iter()
                .any(|c| c.ends_with(&format!("--remove {kept}"))),
            "removed {kept}: {calls:#?}"
        );
    }
    let created = calls
        .iter()
        .position(|c| c.starts_with("-s fake-serial forward tcp:"))
        .expect("forward never created");
    assert!(
        stale_1.unwrap() < created && stale_4.unwrap() < created,
        "{calls:#?}"
    );
    wait_dead(fake.helper_pid()).await;
}

/// adb picks the local port (`forward tcp:0`, printing it): the session connects to that port,
/// not one it guessed. The fake answers with the port of a listener this test holds.
#[tokio::test]
async fn start_uses_the_port_adb_chose() {
    let fake = FakeAdb::new("chosen", "0");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    std::fs::write(fake.dir.join("forward_port"), port.to_string()).unwrap();
    let accepted = tokio::spawn(async move { listener.accept().await.is_ok() });
    // No helper speaks behind the listener, so the handshake fails; the connect is the point.
    let _ = tokio::time::timeout(
        Duration::from_secs(10),
        start(&fake.adb(), HelloOpts::default()),
    )
    .await;
    assert!(
        tokio::time::timeout(Duration::from_secs(1), accepted)
            .await
            .expect("the session never connected to adb's port")
            .unwrap(),
        "accept failed"
    );
    let calls = fake.calls();
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with("-s fake-serial forward tcp:0 localabstract:lantern-")),
        "{calls:#?}"
    );
    assert!(
        calls.contains(&format!("-s fake-serial forward --remove tcp:{port}")),
        "adb's port not removed: {calls:#?}"
    );
    wait_dead(fake.helper_pid()).await;
}

/// A flapping adb: every `track-devices` client prints one list and exits at once. Decoding a
/// list must not reset the restart backoff (only a client that stayed up >= 5 s does), so the
/// restarts slow down 250 ms -> 500 ms -> 1 s instead of hammering every 250 ms.
#[tokio::test]
async fn flapping_track_devices_backs_off() {
    use futures_util::StreamExt;
    use lantern::adb::{track_devices_with, DeviceEvent};

    let fake = FakeAdb::with_script("flap", "adb-flap", "0");
    let events = track_devices_with(&fake.program);
    tokio::pin!(events);
    let mut onlines = 0;
    let window = tokio::time::sleep(Duration::from_millis(1600));
    tokio::pin!(window);
    loop {
        tokio::select! {
            event = events.next() => {
                if matches!(event, Some(DeviceEvent::Online(ref s)) if s == "dev") {
                    onlines += 1;
                }
            }
            _ = &mut window => break,
        }
    }
    // Spawns at ~0, 0.25, 0.75 s (next at 1.75 s). Without backoff growth: ~6-7.
    assert!(
        (2..=4).contains(&onlines),
        "track-devices restarted {onlines} times in 1.6 s"
    );
    let spawns = fake.calls().len();
    assert!(
        (onlines..=onlines + 1).contains(&spawns),
        "spawns={spawns} onlines={onlines}"
    );
}

/// Each full device list ends with `Listed`, after its edges: lanternd's start-up check waits
/// for the first one.
#[tokio::test]
async fn track_devices_marks_each_list() {
    use futures_util::StreamExt;
    use lantern::adb::{track_devices_with, DeviceEvent};

    let fake = FakeAdb::with_script("flap", "adb-flap", "0");
    let events = track_devices_with(&fake.program);
    tokio::pin!(events);
    let first: Vec<DeviceEvent> = tokio::time::timeout(Duration::from_secs(5), async {
        vec![events.next().await.unwrap(), events.next().await.unwrap()]
    })
    .await
    .expect("track-devices events");
    assert_eq!(
        first,
        [DeviceEvent::Online("dev".into()), DeviceEvent::Listed]
    );
}

/// lanternd started before adb was reachable: the first spawn fails, and the next one asks for
/// the program again (here: the fake), so the phone still comes online.
#[tokio::test]
async fn track_devices_reresolves_after_a_failed_spawn() {
    use futures_util::StreamExt;
    use lantern::adb::{track_devices_from, DeviceEvent};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let fake = FakeAdb::with_script("reresolve", "adb-flap", "0");
    let missing = fake.dir.join("no-adb");
    let program = fake.program.clone();
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = asked.clone();
    let events = track_devices_from(move || {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            missing.clone().into_os_string()
        } else {
            program.clone().into_os_string()
        }
    });
    tokio::pin!(events);
    let online = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(DeviceEvent::Online(serial)) = events.next().await {
                break serial;
            }
        }
    })
    .await
    .expect("the fake's Online within 3 s");
    assert_eq!(online, "dev");
    assert!(asked.load(Ordering::SeqCst) >= 2);
}

/// Log capture for this test binary: one global subscriber, installed once, whose writer appends
/// to the calling thread's capture buffer (output on other threads is dropped). A scoped
/// `set_default` subscriber flaked: a callsite first hit on another test thread with no
/// subscriber caches `Interest::never`. With a global default every callsite stays enabled.
mod log_capture {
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

    /// Captures this thread's log output until the returned guard drops.
    pub fn start() -> Capture {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let subscriber = tracing_subscriber::fmt()
                .with_writer(|| Writer)
                .with_ansi(false)
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .expect("no other global subscriber in this test binary");
        });
        let buf = Arc::new(Mutex::new(Vec::new()));
        BUF.with(|b| *b.borrow_mut() = Some(buf.clone()));
        Capture(buf)
    }

    pub struct Capture(Arc<Mutex<Vec<u8>>>);

    impl Capture {
        pub fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
    }

    impl Drop for Capture {
        fn drop(&mut self) {
            BUF.with(|b| *b.borrow_mut() = None);
        }
    }
}

/// adb missing for a while: `failed to start adb track-devices` is logged once per missing
/// stretch (not on every ~5 s retry), and again after a successful spawn when adb goes missing
/// once more. Device item 35 looks for that line, so a stretch must still log it once.
#[tokio::test]
async fn track_devices_spawn_error_logged_once_per_missing_stretch() {
    use futures_util::StreamExt;
    use lantern::adb::{track_devices_from, DeviceEvent};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let log = log_capture::start();

    let fake = FakeAdb::with_script("stretch", "adb-flap", "0");
    let missing = fake.dir.join("no-adb");
    let program = fake.program.clone();
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = asked.clone();
    // Spawns 0-1 and 3 fail (two missing stretches); 2 and 4+ run the fake. With the backoff
    // that is ~0, 0.25, 0.75 (fake), 1.75, 3.75 s (fake).
    let events = track_devices_from(move || match counter.fetch_add(1, Ordering::SeqCst) {
        0..=1 | 3 => missing.clone().into_os_string(),
        _ => program.clone().into_os_string(),
    });
    tokio::pin!(events);
    let mut onlines = 0;
    while onlines < 2 {
        if let Some(DeviceEvent::Online(_)) = events.next().await {
            onlines += 1;
        }
    }
    assert!(asked.load(Ordering::SeqCst) >= 5);
    let text = log.text();
    let errors = text
        .lines()
        .filter(|l| l.contains("ERROR") && l.contains("failed to start adb track-devices"))
        .count();
    assert_eq!(errors, 2, "{text}");
}

/// undo-setup's `adb devices` is bounded: a hung adb is killed and reaped.
#[test]
fn devices_text_times_out() {
    let fake = FakeAdb::with_script("hang", "adb-hang", "0");
    let started = std::time::Instant::now();
    let result = lantern::adb::devices_text_with(&fake.program, Duration::from_secs(1));
    let elapsed = started.elapsed();
    assert!(result.is_err(), "{result:?}");
    assert!(elapsed < Duration::from_secs(3), "took {elapsed:?}");
    let pid: u32 = std::fs::read_to_string(fake.dir.join("hang.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // Gone entirely: killed and reaped (a zombie still has a /proc entry).
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "adb devices child {pid} left behind"
    );
}

#[test]
fn devices_text_returns_adbs_output() {
    let fake = FakeAdb::with_script("devices", "adb-devices", "0");
    let text = lantern::adb::devices_text_with(&fake.program, Duration::from_secs(5)).unwrap();
    assert_eq!(text, "List of devices attached\nS1\tdevice\n");
}

fn position(calls: &[String], pred: impl Fn(&str) -> bool) -> Option<usize> {
    calls.iter().position(|c| pred(c))
}

fn helper_spawned(c: &str) -> bool {
    c.starts_with("-s fake-serial shell CLASSPATH=")
}

/// A previous session's helper (Main or its Cleanup) may still be restoring the phone; the next
/// session must not start until it is gone, or the two race on the stay-awake setting.
#[tokio::test]
async fn start_waits_for_previous_helpers_to_exit() {
    let fake = FakeAdb::new("wait", "0");
    std::fs::write(fake.dir.join("helpers"), "4242\n4243\n").unwrap();
    std::fs::write(fake.dir.join("polls"), "3").unwrap();
    let _ = start(&fake.adb(), HelloOpts::default()).await;
    let calls = fake.calls();
    let polls: Vec<usize> = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.contains(" shell pgrep"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(
        polls.len(),
        4,
        "3 polls saw helpers, the 4th none: {calls:#?}"
    );
    let spawned = position(&calls, helper_spawned).expect("helper never spawned");
    assert!(polls.iter().all(|&p| p < spawned), "{calls:#?}");
    assert!(
        !calls.iter().any(|c| c.contains(" shell kill")),
        "killed helpers that exited on their own: {calls:#?}"
    );
    wait_dead(fake.helper_pid()).await;
}

/// Helpers still alive after the bound are ours: kill them, then go on (the persisted journal
/// on the phone keeps the true original setting).
#[tokio::test]
async fn previous_helpers_alive_after_the_bound_are_killed() {
    let fake = FakeAdb::new("kill", "0");
    std::fs::write(fake.dir.join("helpers"), "4242\n4243\n").unwrap();
    let t0 = Instant::now();
    wait_for_previous_helpers(&fake.adb(), Duration::from_millis(400))
        .await
        .unwrap();
    let elapsed = t0.elapsed();
    assert!(
        elapsed >= Duration::from_millis(400) && elapsed < Duration::from_secs(3),
        "{elapsed:?}"
    );
    let calls = fake.calls();
    let kill = position(&calls, |c| c == "-s fake-serial shell kill -9 4242 4243")
        .unwrap_or_else(|| panic!("helpers not killed: {calls:#?}"));
    let last_poll = calls
        .iter()
        .rposition(|c| c.contains(" shell pgrep"))
        .unwrap();
    assert!(kill < last_poll, "no re-check after the kill: {calls:#?}");
}

#[tokio::test]
async fn no_previous_helpers_means_one_poll() {
    let fake = FakeAdb::new("none", "0");
    wait_for_previous_helpers(&fake.adb(), Duration::from_secs(10))
        .await
        .unwrap();
    let calls = fake.calls();
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert!(calls[0].contains(" shell pgrep"), "{calls:#?}");
}

/// Old helper jars on the phone (other content hashes) are removed at deploy; the current
/// jar and anything else in /data/local/tmp are kept.
#[tokio::test]
async fn start_prunes_old_helper_jars() {
    let fake = FakeAdb::new("prune", "0");
    let _ = start(&fake.adb(), HelloOpts::default()).await;
    let calls = fake.calls();
    let push = position(&calls, |c| c.contains(" push ")).expect("no push");
    let remote = calls[push].split_whitespace().last().unwrap().to_owned();
    assert!(
        remote.starts_with("/data/local/tmp/lantern-helper-"),
        "{remote}"
    );
    let prune = position(&calls, |c| c.contains("lantern-helper-*.jar"))
        .unwrap_or_else(|| panic!("old jars not pruned: {calls:#?}"));
    assert!(
        calls[prune].contains(&remote),
        "prune must spare {remote}: {}",
        calls[prune]
    );
    assert!(prune > push, "{calls:#?}");
    // Only once no earlier helper (or its Cleanup) can still be running from an old jar.
    let last_pgrep = calls
        .iter()
        .rposition(|c| c.contains(" shell pgrep"))
        .expect("no pgrep");
    assert!(prune > last_pgrep, "prune before the wait: {calls:#?}");
    wait_dead(fake.helper_pid()).await;
}

/// Concurrent starts in one process must not share the host-side temp copy of the jar.
#[tokio::test]
async fn concurrent_starts_use_distinct_host_jar_paths() {
    let fakes: Vec<FakeAdb> = (0..4)
        .map(|i| FakeAdb::new(&format!("jar{i}"), "0"))
        .collect();
    let starts = fakes.iter().map(|f| {
        let adb = f.adb();
        async move {
            start(&adb, HelloOpts::default())
                .await
                .err()
                .map(|e| format!("{e:#}"))
        }
    });
    let results = futures_util::future::join_all(starts).await;
    let mut locals = Vec::new();
    for (fake, error) in fakes.iter().zip(&results) {
        if let Some(error) = error {
            assert!(error.contains("connect to helper"), "{error}");
        }
        let calls = fake.calls();
        let push = position(&calls, |c| c.contains(" push ")).expect("no push");
        locals.push(calls[push].split_whitespace().nth(3).unwrap().to_owned());
        wait_dead(fake.helper_pid()).await;
    }
    let distinct: std::collections::BTreeSet<_> = locals.iter().collect();
    assert_eq!(
        distinct.len(),
        locals.len(),
        "shared host jar path: {locals:?}"
    );
    for local in &locals {
        assert!(
            !Path::new(local).exists(),
            "host temp jar left behind: {local}"
        );
    }
}

// --- companion install ------------------------------------------------------------------------

use lantern::daemon::companion::{self, ensure, record_setup, Install, Setup};

const BASE_APK: &str = "/data/app/~~x==/dev.lantern.companion-y==/base.apk";

fn remote_apk() -> String {
    format!(
        "/data/local/tmp/lantern-companion-{}.apk",
        &companion::companion_sha()[..16]
    )
}

impl FakeAdb {
    fn write(&self, name: &str, body: &str) {
        std::fs::write(self.dir.join(name), body).unwrap();
    }

    /// The companion is installed with an APK whose SHA-256 is `sha`.
    fn installed(&self, sha: &str) {
        self.write("pm_path", &format!("package:{BASE_APK}\n"));
        self.write("apk_sha", &format!("{sha}  {BASE_APK}\n"));
    }
}

fn assert_targets_serial(calls: &[String]) {
    for call in calls {
        assert!(
            call.starts_with("-s fake-serial "),
            "untargeted adb call: {call}"
        );
    }
}

#[tokio::test]
async fn ensure_current_when_sha_matches() {
    let fake = FakeAdb::new("comp-current", "0");
    fake.installed(&companion::companion_sha());
    let got = ensure(&fake.adb()).await.unwrap();
    assert_eq!(got, Install::Current);
    let calls = fake.calls();
    assert_eq!(
        calls,
        vec![
            "-s fake-serial shell pm path --user 0 dev.lantern.companion".to_owned(),
            format!("-s fake-serial shell sha256sum {BASE_APK}"),
        ]
    );
}

#[tokio::test]
async fn ensure_installs_when_missing() {
    let fake = FakeAdb::new("comp-missing", "0");
    let got = ensure(&fake.adb()).await.unwrap();
    assert_eq!(got, Install::Installed);
    let calls = fake.calls();
    assert_targets_serial(&calls);
    let remote = remote_apk();
    let push = position(&calls, |c| c.contains(" push ") && c.ends_with(&remote))
        .unwrap_or_else(|| panic!("apk not pushed to {remote}: {calls:#?}"));
    let install = position(&calls, |c| {
        c == format!("-s fake-serial shell pm install -r -d --user 0 {remote}")
    })
    .unwrap_or_else(|| panic!("no pm install: {calls:#?}"));
    let rm = position(&calls, |c| {
        c == format!("-s fake-serial shell rm -f {remote}")
    })
    .unwrap_or_else(|| panic!("pushed apk not removed: {calls:#?}"));
    assert!(push < install && install < rm, "{calls:#?}");
    // The host-side temp copy is gone too.
    let local = calls[push].split_whitespace().nth(3).unwrap();
    assert!(
        !Path::new(local).exists(),
        "host temp apk left behind: {local}"
    );
}

#[tokio::test]
async fn ensure_updates_an_outdated_companion() {
    let fake = FakeAdb::new("comp-old", "0");
    fake.installed(&"0".repeat(64));
    assert_eq!(ensure(&fake.adb()).await.unwrap(), Install::Updated);
    let calls = fake.calls();
    assert!(
        calls
            .iter()
            .any(|c| c.contains(" pm install -r -d --user 0 ")),
        "{calls:#?}"
    );
    assert!(
        !calls.iter().any(|c| c.contains(" pm uninstall ")),
        "{calls:#?}"
    );
}

#[tokio::test]
async fn ensure_reinstalls_on_incompatible_signature() {
    let fake = FakeAdb::new("comp-incompat", "0");
    fake.installed(&"0".repeat(64));
    fake.write(
        "install_results",
        "Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: Existing package dev.lantern.companion signatures do not match newer version; ignoring!]\nSuccess\n",
    );
    assert_eq!(ensure(&fake.adb()).await.unwrap(), Install::Updated);
    let calls = fake.calls();
    assert_targets_serial(&calls);
    let installs: Vec<usize> = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.contains(" pm install "))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(installs.len(), 2, "{calls:#?}");
    let uninstall = position(&calls, |c| {
        c == "-s fake-serial shell pm uninstall --user 0 dev.lantern.companion"
    })
    .unwrap_or_else(|| panic!("no uninstall: {calls:#?}"));
    assert!(
        installs[0] < uninstall && uninstall < installs[1],
        "{calls:#?}"
    );
    let rm = position(&calls, |c| {
        c == format!("-s fake-serial shell rm -f {}", remote_apk())
    })
    .expect("pushed apk not removed");
    assert!(rm > installs[1], "{calls:#?}");
}

#[tokio::test]
async fn ensure_retries_an_incompatible_signature_only_once() {
    let fake = FakeAdb::new("comp-incompat2", "0");
    fake.installed(&"0".repeat(64));
    let incompatible = "Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: signatures do not match]\n";
    fake.write("install_results", &incompatible.repeat(3));
    let error = ensure(&fake.adb()).await.unwrap_err();
    assert!(
        format!("{error:#}").contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE"),
        "{error:#}"
    );
    let calls = fake.calls();
    assert_eq!(
        calls.iter().filter(|c| c.contains(" pm install ")).count(),
        2,
        "{calls:#?}"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.contains(" pm uninstall "))
            .count(),
        1,
        "{calls:#?}"
    );
}

#[tokio::test]
async fn ensure_always_removes_pushed_apk() {
    let fake = FakeAdb::new("comp-fail", "0");
    fake.write(
        "install_results",
        "Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]\n",
    );
    let error = ensure(&fake.adb()).await.unwrap_err();
    assert!(
        format!("{error:#}").contains("INSTALL_FAILED_INSUFFICIENT_STORAGE"),
        "{error:#}"
    );
    let calls = fake.calls();
    let install = position(&calls, |c| c.contains(" pm install ")).expect("no install");
    let rm = position(&calls, |c| {
        c == format!("-s fake-serial shell rm -f {}", remote_apk())
    })
    .unwrap_or_else(|| panic!("pushed apk not removed after a failed install: {calls:#?}"));
    assert!(rm > install, "{calls:#?}");
    assert!(
        !calls.iter().any(|c| c.contains(" pm uninstall ")),
        "{calls:#?}"
    );
}

fn state_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "lantern-state-{tag}-{}-{nanos}",
        std::process::id()
    ))
}

type Notes = std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>;

fn recording_setup(state: &Path) -> (Setup, Notes) {
    let notes: Notes = Default::default();
    let sink = notes.clone();
    let setup = Setup::new(Some(state.to_owned()), move |summary: &str, body: &str| {
        sink.lock()
            .unwrap()
            .push((summary.to_owned(), body.to_owned()));
    });
    (setup, notes)
}

#[tokio::test]
async fn setup_notifies_the_first_install_only() {
    let fake = FakeAdb::new("setup-first", "0");
    let state = state_dir("first");
    let (setup, notes) = recording_setup(&state);
    setup.prepare(&fake.adb(), false).await;
    fake.installed(&companion::companion_sha());
    setup.prepare(&fake.adb(), false).await;
    let notes = notes.lock().unwrap().clone();
    assert_eq!(
        notes,
        vec![(
            "Lantern set up your phone".to_owned(),
            "Installed the Lantern companion app (keyboard and app list) on fake-serial. \
             Run `lantern undo-setup` to remove it."
                .to_owned()
        )]
    );
    let record = std::fs::read_to_string(state.join("devices/fake-serial.json")).unwrap();
    let record: serde_json::Value = serde_json::from_str(&record).unwrap();
    assert_eq!(record["companion"], serde_json::json!(true));
    assert!(record["since"].as_u64().unwrap() > 1_700_000_000);
    let _ = std::fs::remove_dir_all(&state);
}

/// The phone's name goes into its device record, from the first source that has one:
/// `device_name`, then `ro.product.marketname`, then manufacturer + model.
#[tokio::test]
async fn setup_records_the_phone_name() {
    let fake = FakeAdb::new("setup-name", "0");
    let state = state_dir("name");
    let (setup, _notes) = recording_setup(&state);
    let name = |state: &Path| -> Option<String> {
        let record = std::fs::read_to_string(state.join("devices/fake-serial.json")).unwrap();
        let record: serde_json::Value = serde_json::from_str(&record).unwrap();
        assert_eq!(record["companion"], serde_json::json!(true));
        record["name"].as_str().map(str::to_owned)
    };
    std::fs::write(fake.dir.join("prop_ro.product.manufacturer"), "Xiaomi\n").unwrap();
    std::fs::write(fake.dir.join("prop_ro.product.model"), "2107113SG\n").unwrap();
    setup.prepare(&fake.adb(), false).await;
    assert_eq!(name(&state).as_deref(), Some("Xiaomi 2107113SG"));
    std::fs::write(fake.dir.join("prop_ro.product.marketname"), "Mi 11T Pro\n").unwrap();
    setup.prepare(&fake.adb(), false).await;
    assert_eq!(name(&state).as_deref(), Some("Mi 11T Pro"));
    std::fs::write(fake.dir.join("device_name"), " Xiaomi 11T Pro\r\n").unwrap();
    setup.prepare(&fake.adb(), false).await;
    assert_eq!(name(&state).as_deref(), Some("Xiaomi 11T Pro"));
    let calls = fake.calls();
    assert!(
        calls
            .iter()
            .any(|c| c.contains("shell settings get global device_name")),
        "{calls:#?}"
    );
    let _ = std::fs::remove_dir_all(&state);
}

/// The companion update (`pm install -r`, which kills the companion's process) must not run while
/// a previous session's helper or its Cleanup may still be restoring the keyboard through it:
/// wait for the previous helpers first, then prepare the companion, then start.
#[tokio::test]
async fn start_with_companion_waits_for_previous_helpers_before_the_companion_update() {
    let fake = FakeAdb::new("comp-order", "0");
    fake.installed(&"0".repeat(64)); // outdated: prepare() will install
    std::fs::write(fake.dir.join("helpers"), "4242\n").unwrap();
    std::fs::write(fake.dir.join("polls"), "2").unwrap();
    let state = state_dir("order");
    let (setup, _notes) = recording_setup(&state);
    let _ = start_with_companion(&fake.adb(), &setup, HelloOpts::default).await;
    let calls = fake.calls();
    let first_pm = position(&calls, |c| c.contains(" shell pm "))
        .unwrap_or_else(|| panic!("companion never prepared: {calls:#?}"));
    let install = position(&calls, |c| c.contains(" pm install "))
        .unwrap_or_else(|| panic!("no companion update: {calls:#?}"));
    let gone = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.contains(" shell pgrep"))
        .map(|(i, _)| i)
        .nth(2)
        .unwrap_or_else(|| panic!("never saw the helpers gone: {calls:#?}"));
    assert!(
        gone < first_pm && first_pm < install,
        "prepare before the previous helpers exited: {calls:#?}"
    );
    let spawned = position(&calls, helper_spawned).expect("helper never spawned");
    assert!(install < spawned, "{calls:#?}");
    wait_dead(fake.helper_pid()).await;
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn setup_failure_notifies_once_per_run_and_records_nothing() {
    let fake = FakeAdb::new("setup-fail", "0");
    fake.write(
        "install_results",
        &"Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]\n".repeat(4),
    );
    let state = state_dir("fail");
    let (setup, notes) = recording_setup(&state);
    setup.prepare(&fake.adb(), false).await;
    setup.prepare(&fake.adb(), false).await;
    let notes = notes.lock().unwrap().clone();
    assert_eq!(notes.len(), 1, "{notes:#?}");
    assert_eq!(notes[0].0, "Lantern couldn't install its companion app");
    assert!(
        !notes[0].1.contains('\n'),
        "body is the first line: {:?}",
        notes[0].1
    );
    assert!(
        notes[0].1.contains("INSTALL_FAILED_INSUFFICIENT_STORAGE"),
        "{:?}",
        notes[0].1
    );
    assert!(!state.join("devices/fake-serial.json").exists());
    let _ = std::fs::remove_dir_all(&state);
}

#[test]
fn record_setup_is_true_only_the_first_time() {
    let state = state_dir("record");
    assert!(record_setup(&state, "fake-serial", Install::Installed).unwrap());
    assert!(!record_setup(&state, "fake-serial", Install::Current).unwrap());
    assert!(record_setup(&state, "other", Install::Current).unwrap());
    let _ = std::fs::remove_dir_all(&state);
}

// --- lantern undo-setup -----------------------------------------------------------------------

use futures_util::future::BoxFuture;
use lantern::daemon::companion::{read_record, record_name};
use lantern::undo;

/// A daemon socket path nobody listens on (lanternd stopped).
fn no_daemon() -> PathBuf {
    state_dir("nosock").join("daemon.sock")
}

/// The saved-PIN hook of an undo that must never reach the wallet.
fn never_wallet(serial: String) -> BoxFuture<'static, Result<usize, String>> {
    panic!("the wallet was called for {serial}")
}

/// `undo::run` minus the real catalogue: the menu-entry step must never touch the desktop's
/// `~/.local/share/applications` from a test, so it is a no-op here (`undo.rs` unit tests cover
/// it in scratch dirs).
async fn run_undo(fake: &FakeAdb, state: &Path) -> (bool, String) {
    undo::check_daemon(&no_daemon()).unwrap();
    let mut out = Vec::new();
    let ok = undo::run_steps(
        &fake.adb(),
        state,
        &|_: &str| Ok(0),
        &never_wallet,
        &mut out,
    )
    .await
    .unwrap();
    (ok, String::from_utf8(out).unwrap())
}

fn forget_call(c: &str) -> bool {
    c.starts_with("-s fake-serial shell CLASSPATH=/data/local/tmp/lantern-helper-")
        && c.ends_with(" app_process / dev.lantern.helper.Main --forget")
}

#[tokio::test]
async fn undo_setup_pushes_the_jar_then_forgets_and_uninstalls() {
    let fake = FakeAdb::new("undo", "0");
    fake.installed(&companion::companion_sha());
    let state = state_dir("undo");
    assert!(record_setup(&state, "fake-serial", Install::Installed).unwrap());
    let (ok, out) = run_undo(&fake, &state).await;
    let calls = fake.calls();
    assert!(ok, "{out}\n{calls:#?}");
    assert_targets_serial(&calls);
    // --forget deletes the jar it runs from, so the jar is pushed first when missing.
    let push = position(&calls, |c| {
        c.contains(" push ") && c.contains("lantern-helper-")
    })
    .unwrap_or_else(|| panic!("jar not pushed: {calls:#?}"));
    let forget = position(&calls, forget_call).unwrap_or_else(|| panic!("no --forget: {calls:#?}"));
    let jar = calls[push].split_whitespace().last().unwrap();
    assert!(
        calls[forget].contains(&format!("CLASSPATH={jar} ")),
        "{calls:#?}"
    );
    let uninstall = position(&calls, |c| {
        c == "-s fake-serial shell pm uninstall --user 0 dev.lantern.companion"
    })
    .unwrap_or_else(|| panic!("companion not uninstalled: {calls:#?}"));
    assert!(push < forget && forget < uninstall, "{calls:#?}");
    let record = read_record(&state, "fake-serial").expect("the record is kept");
    assert!(
        record.off && !record.live && !record.companion,
        "{record:?}"
    );
    assert_eq!(
        out.lines().last(),
        Some("device record: kept, switched off"),
        "{out}"
    );
    assert_eq!(out.lines().count(), 6, "one line per step: {out}");
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn undo_setup_reuses_a_present_jar_and_tolerates_a_missing_companion() {
    let fake = FakeAdb::new("undo-present", "0");
    let sha = lantern::daemon::session::helper_sha();
    fake.write(
        "jar_sha",
        &format!("{sha}  /data/local/tmp/lantern-helper-{sha}.jar\n"),
    );
    let state = state_dir("undo-present");
    let (ok, out) = run_undo(&fake, &state).await;
    let calls = fake.calls();
    assert!(ok, "{out}\n{calls:#?}");
    assert!(!calls.iter().any(|c| c.contains(" push ")), "{calls:#?}");
    assert!(calls.iter().any(|c| forget_call(c)), "{calls:#?}");
    assert!(
        !calls.iter().any(|c| c.contains(" pm uninstall ")),
        "nothing to uninstall: {calls:#?}"
    );
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn undo_setup_failure_exits_nonzero_and_keeps_going() {
    let fake = FakeAdb::new("undo-fail", "0");
    fake.installed(&companion::companion_sha());
    fake.write("forget_fail", "");
    let state = state_dir("undo-fail");
    assert!(record_setup(&state, "fake-serial", Install::Installed).unwrap());
    let (ok, out) = run_undo(&fake, &state).await;
    let calls = fake.calls();
    assert!(!ok, "a failed step must fail the run: {out}");
    assert!(
        calls.iter().any(|c| c.contains(" pm uninstall ")),
        "later steps still run: {calls:#?}"
    );
    assert!(out.contains("forget failed: boom"), "{out}");
    assert_eq!(out.lines().count(), 6, "one line per step: {out}");
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn undo_run_steps_keeps_record_when_forget_fails() {
    let fake = FakeAdb::new("undo-steps", "0");
    fake.installed(&companion::companion_sha());
    fake.write("forget_fail", "");
    let state = state_dir("undo-steps");
    assert!(record_setup(&state, "fake-serial", Install::Installed).unwrap());
    let removed = std::sync::Mutex::new(Vec::<String>::new());
    let remove_entries = |serial: &str| -> anyhow::Result<usize> {
        removed.lock().unwrap().push(serial.to_owned());
        Ok(3)
    };
    let mut out = Vec::new();
    let ok = undo::run_steps(
        &fake.adb(),
        &state,
        &remove_entries,
        &never_wallet,
        &mut out,
    )
    .await
    .unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(!ok, "{out}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 6, "{out}");
    assert!(lines[0].starts_with("helper --forget: FAILED"), "{out}");
    assert_eq!(lines[1], "notifications: not granted", "{out}");
    assert!(lines[2].starts_with("companion:"), "{out}");
    assert_eq!(lines[3], "catalogue: removed 3 entries", "{out}");
    assert_eq!(lines[4], "saved PIN: none", "{out}");
    assert_eq!(
        lines[5], "device record: kept, switched off (phone steps failed)",
        "{out}"
    );
    assert_eq!(*removed.lock().unwrap(), ["fake-serial"]);
    // Switched off, but still set up: the phone keeps Lantern's files.
    let record = read_record(&state, "fake-serial").expect("the record is kept");
    assert!(record.off && !record.live && record.companion, "{record:?}");
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn undo_keeps_record_switched_off() {
    let fake = FakeAdb::new("undo-off", "0");
    fake.installed(&companion::companion_sha());
    let state = state_dir("undo-off");
    assert!(record_setup(&state, "fake-serial", Install::Installed).unwrap());
    assert!(record_name(&state, "fake-serial", "Phone").unwrap());
    lantern::daemon::companion::set_live(&state, "fake-serial", true).unwrap();
    let mut out = Vec::new();
    let ok = undo::run_steps(
        &fake.adb(),
        &state,
        &|_: &str| Ok(0),
        &never_wallet,
        &mut out,
    )
    .await
    .unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(ok, "{out}");
    assert_eq!(
        out.lines().last(),
        Some("device record: kept, switched off")
    );
    let record = read_record(&state, "fake-serial").expect("the record is kept");
    assert!(record.off, "{record:?}");
    assert!(!record.live, "{record:?}");
    assert!(!record.companion, "setting it up again says so: {record:?}");
    assert_eq!(record.name.as_deref(), Some("Phone"), "other keys stay");
    // Set up again: it counts as new.
    assert!(record_setup(&state, "fake-serial", Install::Installed).unwrap());
    let _ = std::fs::remove_dir_all(&state);
}

// --- Plan 7: the undo forgets the saved PIN --------------------------------------------------

use lantern::daemon::companion::set_remember_pin;

/// `run_steps` with the menu-entry step a no-op and `forget_pin` as the wallet hook.
async fn run_undo_with(
    fake: &FakeAdb,
    state: &Path,
    forget_pin: &(dyn Fn(String) -> BoxFuture<'static, Result<usize, String>> + Sync),
) -> (bool, String) {
    let mut out = Vec::new();
    let ok = undo::run_steps(&fake.adb(), state, &|_: &str| Ok(0), forget_pin, &mut out)
        .await
        .unwrap();
    (ok, String::from_utf8(out).unwrap())
}

#[tokio::test]
async fn undo_forgets_the_saved_pin_record_first() {
    let fake = FakeAdb::new("undo-pin", "0");
    fake.installed(&companion::companion_sha());
    let state = state_dir("undo-pin");
    assert!(record_setup(&state, "fake-serial", Install::Installed).unwrap());
    assert!(set_remember_pin(&state, "fake-serial").unwrap());
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (seen, at) = (calls.clone(), state.clone());
    let forget_pin = move |serial: String| -> BoxFuture<'static, Result<usize, String>> {
        seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(serial, "fake-serial");
        // The owed delete is on record before the wallet is asked.
        let record = read_record(&at, &serial).expect("the record");
        assert!(record.pin_rejected && !record.remember_pin, "{record:?}");
        Box::pin(async { Ok(1) })
    };
    let (ok, out) = run_undo_with(&fake, &state, &forget_pin).await;
    assert!(ok, "{out}");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 6, "{out}");
    assert_eq!(lines[4], "saved PIN: forgotten", "{out}");
    assert_eq!(lines[5], "device record: kept, switched off", "{out}");
    let json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(companion::record_path(&state, "fake-serial")).unwrap(),
    )
    .unwrap();
    assert!(json.get("remember_pin").is_none(), "{json}");
    assert!(json.get("pin_rejected").is_none(), "{json}");
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn undo_without_pin_keys_never_calls_the_wallet() {
    let fake = FakeAdb::new("undo-nopin", "0");
    fake.installed(&companion::companion_sha());
    let state = state_dir("undo-nopin");
    assert!(record_setup(&state, "fake-serial", Install::Installed).unwrap());
    let (ok, out) = run_undo_with(&fake, &state, &never_wallet).await;
    assert!(ok, "{out}");
    assert_eq!(out.lines().nth(4), Some("saved PIN: none"), "{out}");
    let record = read_record(&state, "fake-serial").unwrap();
    assert!(!record.remember_pin && !record.pin_rejected, "{record:?}");
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn undo_forget_failure_keeps_rejected_and_fails() {
    let fake = FakeAdb::new("undo-pinfail", "0");
    fake.installed(&companion::companion_sha());
    let state = state_dir("undo-pinfail");
    assert!(record_setup(&state, "fake-serial", Install::Installed).unwrap());
    assert!(set_remember_pin(&state, "fake-serial").unwrap());
    let forget_pin = |_serial: String| -> BoxFuture<'static, Result<usize, String>> {
        Box::pin(async { Err("timed out".to_owned()) })
    };
    let (ok, out) = run_undo_with(&fake, &state, &forget_pin).await;
    assert!(!ok, "a failed wallet delete fails the run: {out}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 6, "{out}");
    assert!(lines[0].starts_with("helper --forget: "), "{out}");
    assert!(!lines[0].contains("FAILED"), "{out}");
    assert_eq!(lines[1], "notifications: not granted", "{out}");
    assert_eq!(lines[2], "companion: uninstalled", "{out}");
    assert_eq!(lines[3], "catalogue: removed 0 entries", "{out}");
    assert_eq!(lines[4], "saved PIN: FAILED: timed out", "{out}");
    // The phone steps went through: the record says so.
    assert_eq!(lines[5], "device record: kept, switched off", "{out}");
    let record = read_record(&state, "fake-serial").unwrap();
    assert!(record.pin_rejected && !record.remember_pin, "{record:?}");
    assert!(record.off && !record.companion, "{record:?}");
    let _ = std::fs::remove_dir_all(&state);
}

// --- notification access ----------------------------------------------------------------------

use lantern::daemon::companion::{notif_notice, set_notif_access, LISTENER, LISTENER_FULL};

const ALLOW: &str =
    "-s fake-serial shell cmd notification allow_listener dev.lantern.companion/.Notifs 0";
const DISALLOW: &str =
    "-s fake-serial shell cmd notification disallow_listener dev.lantern.companion/.Notifs 0";
const READ: &str =
    "-s fake-serial shell settings --user 0 get secure enabled_notification_listeners";
/// Another app's listener, which every access change must leave in place.
const OTHER: &str = "com.example.other/com.example.other.Listener";

impl FakeAdb {
    fn cmd_calls(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|c| c.contains(" shell cmd notification "))
            .collect()
    }

    fn listeners(&self) -> String {
        std::fs::read_to_string(self.dir.join("listeners"))
            .unwrap_or_else(|_| "null".to_owned())
            .trim()
            .to_owned()
    }
}

/// A phone Lantern set up earlier: the current companion installed and `companion:true`
/// recorded (with a name), plus `extra` keys in its record.
fn set_up_phone(fake: &FakeAdb, state: &Path, extra: serde_json::Value) {
    fake.installed(&companion::companion_sha());
    let path = companion::record_path(state, "fake-serial");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut record = serde_json::json!({"companion": true, "since": 42, "name": "Test Phone",
        "serial": "fake-serial"});
    for (k, v) in extra.as_object().unwrap() {
        record[k] = v.clone();
    }
    std::fs::write(&path, record.to_string()).unwrap();
    fake.write("record_path", path.to_str().unwrap());
}

fn notif_access(state: &Path) -> bool {
    read_record(state, "fake-serial").unwrap().notif_access
}

/// `setup.prepare`, bounded: a hung access step must never hold a test.
async fn prepare(setup: &Setup, fake: &FakeAdb, notifications: bool) -> companion::Prepared {
    tokio::time::timeout(
        Duration::from_secs(15),
        setup.prepare(&fake.adb(), notifications),
    )
    .await
    .expect("prepare within 15 s")
}

/// A fake helper behind `fake`'s forward that answers one hello; yields the hello it read.
fn answering_helper(fake: &FakeAdb) -> tokio::task::JoinHandle<(tokio::net::TcpStream, Vec<u8>)> {
    use lantern_proto::{read_frame_async, write_frame_async, Control, Frame, Kind};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    fake.write(
        "forward_port",
        &listener.local_addr().unwrap().port().to_string(),
    );
    let listener = tokio::net::TcpListener::from_std(listener).unwrap();
    tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let hello = read_frame_async(&mut s).await.unwrap().unwrap();
        let reply = Control::Hello {
            version: 1,
            token: String::new(),
            keyboard: true,
            screen_off: true,
            notifications: true,
        };
        write_frame_async(
            &mut s,
            &Frame {
                kind: Kind::Control,
                stream: 0,
                payload: reply.encode(),
            },
        )
        .await
        .unwrap();
        (s, hello.payload)
    })
}

#[tokio::test]
async fn grant_is_recorded_before_the_command_and_confirmed() {
    let fake = FakeAdb::new("grant", "0");
    let state = state_dir("grant");
    set_up_phone(&fake, &state, serde_json::json!({}));
    fake.write("listeners", &format!("{OTHER}\n"));
    let (setup, notes) = recording_setup(&state);
    let prepared = setup.prepare(&fake.adb(), true).await;
    assert_eq!(prepared.install, Some(Install::Current));
    assert_eq!(prepared.notif_note, None);
    let calls = fake.calls();
    assert_targets_serial(&calls);
    assert_eq!(fake.cmd_calls(), [ALLOW], "{calls:#?}");
    let first_read = position(&calls, |c| c == READ).expect("no read before the grant");
    let allow = position(&calls, |c| c == ALLOW).unwrap();
    let last_read = calls.iter().rposition(|c| c == READ).unwrap();
    assert!(first_read < allow && allow < last_read, "{calls:#?}");
    // Journaled first: the record already said so when the phone was changed.
    let at_allow: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fake.dir.join("record_at_allow")).unwrap())
            .unwrap();
    assert_eq!(
        at_allow["notif_access"],
        serde_json::json!(true),
        "{at_allow}"
    );
    assert!(notif_access(&state));
    // The other app's listener stays, first.
    assert_eq!(fake.listeners(), format!("{OTHER}:{LISTENER_FULL}"));
    let (summary, body) = notif_notice("Test Phone");
    assert_eq!(*notes.lock().unwrap(), vec![(summary, body)]);
    // Exactly one: the next connection neither grants nor tells again.
    let again = setup.prepare(&fake.adb(), true).await;
    assert_eq!(again.notif_note, None);
    assert_eq!(fake.cmd_calls().len(), 1);
    assert_eq!(notes.lock().unwrap().len(), 1);

    // A fresh setup grants too, but its setup notice says it: no notif notice.
    let fresh = FakeAdb::new("grant-fresh", "0");
    let fresh_state = state_dir("grant-fresh");
    let (setup, notes) = recording_setup(&fresh_state);
    let prepared = setup.prepare(&fresh.adb(), true).await;
    assert_eq!(prepared.install, Some(Install::Installed));
    assert_eq!(prepared.notif_note, None);
    assert_eq!(fresh.cmd_calls(), [ALLOW]);
    assert!(notif_access(&fresh_state));
    let notes = notes.lock().unwrap().clone();
    assert_eq!(notes.len(), 1, "{notes:#?}");
    assert_eq!(notes[0].0, "Lantern set up your phone");
    assert!(
        notes[0]
            .1
            .contains("It can also show the phone's notifications here"),
        "{notes:#?}"
    );
    let _ = std::fs::remove_dir_all(&state);
    let _ = std::fs::remove_dir_all(&fresh_state);
}

/// Listed but not recorded (granted by hand, or a grant whose result was lost): adopted, the
/// record written true with nothing done on the phone, and the notice shown once.
#[tokio::test]
async fn listed_but_not_recorded_is_adopted_with_the_notice() {
    let fake = FakeAdb::new("listed", "0");
    let state = state_dir("listed");
    set_up_phone(&fake, &state, serde_json::json!({}));
    fake.write("listeners", &format!("{LISTENER}:{OTHER}\n"));
    let (setup, notes) = recording_setup(&state);
    let prepared = prepare(&setup, &fake, true).await;
    assert_eq!(prepared.notif_note, None);
    assert!(fake.cmd_calls().is_empty(), "{:#?}", fake.calls());
    assert!(notif_access(&state));
    assert_eq!(fake.listeners(), format!("{LISTENER}:{OTHER}"));
    assert_eq!(*notes.lock().unwrap(), vec![notif_notice("Test Phone")]);
    // Listed and recorded: nothing, and no second notice.
    let reads = fake.calls().iter().filter(|c| *c == READ).count();
    prepare(&setup, &fake, true).await;
    assert_eq!(
        fake.calls().iter().filter(|c| *c == READ).count(),
        reads + 1,
        "one read"
    );
    assert!(fake.cmd_calls().is_empty());
    assert_eq!(notes.lock().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn failed_grant_clears_the_flag_and_notes_why() {
    let fake = FakeAdb::new("grant-fail", "0");
    let state = state_dir("grant-fail");
    set_up_phone(&fake, &state, serde_json::json!({}));
    fake.write("allow_fail", "");
    let (setup, notes) = recording_setup(&state);
    let prepared = setup.prepare(&fake.adb(), true).await;
    let note = prepared.notif_note.expect("a failed grant notes why");
    assert!(
        note.starts_with("notification access not granted: Error: synthetic failure"),
        "{note}"
    );
    assert!(!notif_access(&state));
    assert!(notes.lock().unwrap().is_empty());
    // Not recorded, so the next connection tries again (and succeeds).
    std::fs::remove_file(fake.dir.join("allow_fail")).unwrap();
    let prepared = setup.prepare(&fake.adb(), true).await;
    assert_eq!(prepared.notif_note, None);
    assert_eq!(fake.cmd_calls(), [ALLOW, ALLOW]);
    assert!(notif_access(&state));
    let _ = std::fs::remove_dir_all(&state);
}

/// The session start still succeeds with a failed grant: `start_with_companion` hands the
/// note to the session instead of failing it.
#[tokio::test]
async fn failed_grant_does_not_fail_the_session() {
    let fake = FakeAdb::new("grant-session", "0");
    let state = state_dir("grant-session");
    set_up_phone(&fake, &state, serde_json::json!({}));
    fake.write("allow_fail", "");
    let helper = answering_helper(&fake);
    let (setup, _notes) = recording_setup(&state);
    let session = tokio::time::timeout(
        Duration::from_secs(15),
        start_with_companion(&fake.adb(), &setup, HelloOpts::default),
    )
    .await
    .expect("start within 15 s")
    .expect("a failed grant never fails the session");
    let note = session
        .notif_note
        .clone()
        .expect("the note rides on the session");
    assert!(
        note.starts_with("notification access not granted: "),
        "{note}"
    );
    let _socket = helper.await.unwrap();
    session.close().await;
    wait_dead(fake.helper_pid()).await;
    let _ = std::fs::remove_dir_all(&state);
}

/// A hung `allow_listener` (adb never answers): the access step's limit ends it, the session
/// still starts, the note says "not confirmed" and the record is written back to false (R15:
/// true only when read back listed). The next
/// connection with a working adb reads the phone again and grants. The limit is injected
/// short, so no test waits the real 5 s.
#[tokio::test]
async fn hung_grant_starts_the_session_within_the_limit_and_the_next_connection_grants() {
    let fake = FakeAdb::new("grant-hang", "0");
    let state = state_dir("grant-hang");
    set_up_phone(&fake, &state, serde_json::json!({}));
    fake.write("listeners", &format!("{OTHER}\n"));
    fake.write("allow_hang", "");
    let helper = answering_helper(&fake);
    let limit = Duration::from_millis(800);
    let (setup, notes) = recording_setup(&state);
    let setup = setup.with_access_limit(limit);
    let t0 = Instant::now();
    let session = tokio::time::timeout(
        Duration::from_secs(15),
        start_with_companion(&fake.adb(), &setup, HelloOpts::default),
    )
    .await
    .expect("start within 15 s")
    .expect("a hung grant never fails the session");
    let elapsed = t0.elapsed();
    assert!(elapsed >= limit, "the hang was waited out: {elapsed:?}");
    assert!(elapsed < limit + Duration::from_secs(3), "{elapsed:?}");
    assert_eq!(
        session.notif_note.as_deref(),
        Some("notification access not confirmed")
    );
    assert_eq!(fake.cmd_calls(), [ALLOW]);
    assert!(
        !notif_access(&state),
        "recorded before the command, never read back: written back to false (R15)"
    );
    assert!(notes.lock().unwrap().is_empty());
    let _socket = helper.await.unwrap();
    session.close().await;
    wait_dead(fake.helper_pid()).await;
    // The next connection, adb working: the phone is read again and granted, with the notice.
    std::fs::remove_file(fake.dir.join("allow_hang")).unwrap();
    let prepared = prepare(&setup, &fake, true).await;
    assert_eq!(prepared.notif_note, None);
    assert_eq!(fake.cmd_calls(), [ALLOW, ALLOW]);
    assert_eq!(fake.listeners(), format!("{OTHER}:{LISTENER_FULL}"));
    assert!(notif_access(&state));
    assert_eq!(*notes.lock().unwrap(), vec![notif_notice("Test Phone")]);
    let _ = std::fs::remove_dir_all(&state);
}

/// A hung `disallow_listener`: bounded by the limit, the record stays true, and the next
/// connection revokes.
#[tokio::test]
async fn hung_revoke_returns_within_the_limit_and_the_next_connection_revokes() {
    let fake = FakeAdb::new("revoke-hang", "0");
    let state = state_dir("revoke-hang");
    set_up_phone(&fake, &state, serde_json::json!({"notif_access": true}));
    fake.write("listeners", &format!("{OTHER}:{LISTENER_FULL}\n"));
    fake.write("disallow_hang", "");
    let limit = Duration::from_millis(800);
    let (setup, _notes) = recording_setup(&state);
    let setup = setup.with_access_limit(limit);
    let t0 = Instant::now();
    let prepared = prepare(&setup, &fake, false).await;
    let elapsed = t0.elapsed();
    assert!(elapsed >= limit, "{elapsed:?}");
    assert!(elapsed < limit + Duration::from_secs(3), "{elapsed:?}");
    assert_eq!(
        prepared.notif_note, None,
        "the setting is off: status says so"
    );
    assert_eq!(fake.cmd_calls(), [DISALLOW]);
    assert!(notif_access(&state), "not confirmed: the record stays true");
    std::fs::remove_file(fake.dir.join("disallow_hang")).unwrap();
    prepare(&setup, &fake, false).await;
    assert_eq!(fake.cmd_calls(), [DISALLOW, DISALLOW]);
    assert_eq!(fake.listeners(), OTHER);
    assert!(!notif_access(&state));
    let _ = std::fs::remove_dir_all(&state);
}

/// R15: `notif_access` is true only when the list was read back holding the companion. A grant
/// whose read-back never confirms within the 3 s retry writes the record back to false; the next
/// connection finds the listener listed with the record false, adopts it and shows the one-time
/// notice, once.
#[tokio::test]
async fn unconfirmed_grant_writes_the_record_back_and_the_next_connection_adopts_it() {
    let fake = FakeAdb::new("grant-lag", "0");
    let state = state_dir("grant-lag");
    set_up_phone(&fake, &state, serde_json::json!({}));
    fake.write("listener_lag", "100");
    let (setup, notes) = recording_setup(&state);
    let t0 = Instant::now();
    let prepared = setup.prepare(&fake.adb(), true).await;
    let elapsed = t0.elapsed();
    assert!(elapsed < Duration::from_millis(5500), "{elapsed:?}");
    assert_eq!(
        prepared.notif_note.as_deref(),
        Some("notification access not confirmed")
    );
    assert!(
        !notif_access(&state),
        "never read back: the record is written back to false"
    );
    assert_eq!(fake.cmd_calls(), [ALLOW]);
    assert!(
        notes.lock().unwrap().is_empty(),
        "no notice before it is confirmed"
    );
    // The grant landed late: the next connection reads it listed with the record false.
    std::fs::remove_file(fake.dir.join("listener_lag")).unwrap();
    let prepared = prepare(&setup, &fake, true).await;
    assert_eq!(prepared.notif_note, None);
    assert_eq!(
        fake.cmd_calls(),
        [ALLOW],
        "adopted: nothing done on the phone"
    );
    assert!(notif_access(&state), "adopted: the record is true");
    assert_eq!(*notes.lock().unwrap(), vec![notif_notice("Test Phone")]);
    // Listed and recorded: no second notice.
    prepare(&setup, &fake, true).await;
    assert_eq!(notes.lock().unwrap().len(), 1, "the notice is sent once");
    let _ = std::fs::remove_dir_all(&state);
}

/// Drives `setup.prepare` (setting on) until its grant is in the read-back (the fake logged
/// `allow_listener` and a read after it), runs `in_flight` there, then drops the future, as
/// `cancel_start` drops a start on device offline, Disconnect, a switch to another phone or
/// lanternd stopping. Waits on the call log, never a fixed time; panics if `prepare` finishes
/// first.
async fn drop_prepare_mid_readback(setup: &Setup, fake: &FakeAdb, in_flight: impl FnOnce()) {
    let adb = fake.adb();
    let mut fut = Box::pin(setup.prepare(&adb, true));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        tokio::select! {
            prepared = &mut fut => {
                panic!("prepare finished before the drop: {:?}", prepared.notif_note)
            }
            _ = tokio::time::sleep(Duration::from_millis(10)) => {
                let calls = fake.calls();
                let in_readback = position(&calls, |c| c == ALLOW)
                    .is_some_and(|allow| calls[allow + 1..].iter().any(|c| c == READ));
                if in_readback {
                    break;
                }
                assert!(Instant::now() < deadline, "no read-back: {calls:#?}");
            }
        }
    }
    in_flight();
    drop(fut);
}

/// I1 (R15 on every way out of the grant): a start dropped while the grant is in its read-back
/// writes the record back to false; the next connection, with the listener listed, adopts it
/// and shows the notice, once.
#[tokio::test]
async fn grant_dropped_mid_readback_writes_the_record_back_and_the_next_connection_adopts_it() {
    let fake = FakeAdb::new("grant-drop", "0");
    let state = state_dir("grant-drop");
    set_up_phone(&fake, &state, serde_json::json!({}));
    fake.write("listeners", &format!("{OTHER}\n"));
    fake.write("listener_lag", "100");
    let (setup, notes) = recording_setup(&state);
    drop_prepare_mid_readback(&setup, &fake, || {
        assert!(notif_access(&state), "recorded before the command");
    })
    .await;
    assert!(
        !notif_access(&state),
        "dropped before the read-back confirmed: written back to false (R15)"
    );
    assert_eq!(fake.cmd_calls(), [ALLOW]);
    assert!(
        notes.lock().unwrap().is_empty(),
        "no notice before it is confirmed"
    );
    // The grant landed: the next connection reads it listed with the record false.
    std::fs::remove_file(fake.dir.join("listener_lag")).unwrap();
    let prepared = prepare(&setup, &fake, true).await;
    assert_eq!(prepared.notif_note, None);
    assert_eq!(
        fake.cmd_calls(),
        [ALLOW],
        "adopted: nothing done on the phone"
    );
    assert!(notif_access(&state), "adopted: the record is true");
    assert_eq!(*notes.lock().unwrap(), vec![notif_notice("Test Phone")]);
    // Listed and recorded: no second notice.
    prepare(&setup, &fake, true).await;
    assert_eq!(notes.lock().unwrap().len(), 1, "the notice is sent once");
    let _ = std::fs::remove_dir_all(&state);
}

/// The adb-error way out of a grant (m3): `allow_listener` hangs past adb's own call timeout
/// inside a longer access limit, so adb itself fails (whether the command ran is unknown). The
/// record is written back to false, the note says "not confirmed", no notice is shown, and the
/// next connection reads the phone again. Once `allow_listener` has started, the clock is
/// paused, so the 10 s call timeout runs out at once.
#[tokio::test]
async fn adb_error_on_the_grant_writes_the_record_back() {
    use lantern::adb::ADB_CALL_TIMEOUT;
    let fake = FakeAdb::new("grant-adb-error", "0");
    let state = state_dir("grant-adb-error");
    set_up_phone(&fake, &state, serde_json::json!({}));
    fake.write("listeners", &format!("{OTHER}\n"));
    fake.write("allow_hang", "");
    let limit = ADB_CALL_TIMEOUT + Duration::from_secs(5);
    let (setup, notes) = recording_setup(&state);
    let setup = setup.with_access_limit(limit);
    let adb = fake.adb();
    let mut fut = Box::pin(setup.prepare(&adb, true));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        tokio::select! {
            prepared = &mut fut => {
                panic!("prepare finished before allow_listener: {:?}", prepared.notif_note)
            }
            _ = tokio::time::sleep(Duration::from_millis(10)) => {
                if fake.cmd_calls() == [ALLOW] {
                    break;
                }
                assert!(Instant::now() < deadline, "no allow_listener: {:#?}", fake.calls());
            }
        }
    }
    assert!(notif_access(&state), "recorded before the command");
    tokio::time::pause();
    let t0 = Instant::now();
    let prepared = fut.await;
    let waited = t0.elapsed();
    tokio::time::resume();
    assert!(
        waited < limit,
        "adb's call timeout ended it, not the access limit: {waited:?}"
    );
    assert_eq!(
        prepared.notif_note.as_deref(),
        Some("notification access not confirmed")
    );
    assert!(
        !notif_access(&state),
        "adb error: written back to false (R15)"
    );
    assert!(notes.lock().unwrap().is_empty());
    // The next connection, adb working: the phone is read again and granted, with the notice.
    std::fs::remove_file(fake.dir.join("allow_hang")).unwrap();
    let prepared = prepare(&setup, &fake, true).await;
    assert_eq!(prepared.notif_note, None);
    assert_eq!(fake.cmd_calls(), [ALLOW, ALLOW]);
    assert!(notif_access(&state));
    assert_eq!(*notes.lock().unwrap(), vec![notif_notice("Test Phone")]);
    let _ = std::fs::remove_dir_all(&state);
}

/// I1: the guard's write-back goes through the record lock's read-modify-write, so his
/// per-phone `off` choice written (by the run loop's writer) while the grant was in flight
/// survives it, as does every other key.
#[tokio::test]
async fn off_written_while_a_grant_is_in_flight_survives_the_write_back() {
    let fake = FakeAdb::new("grant-drop-off", "0");
    let state = state_dir("grant-drop-off");
    set_up_phone(&fake, &state, serde_json::json!({"x_synthetic": 7}));
    fake.write("listeners", &format!("{OTHER}\n"));
    fake.write("listener_lag", "100");
    let (setup, _notes) = recording_setup(&state);
    drop_prepare_mid_readback(&setup, &fake, || {
        assert!(notif_access(&state), "recorded before the command");
        assert!(companion::set_off(&state, "fake-serial", true).unwrap());
    })
    .await;
    let record = read_record(&state, "fake-serial").unwrap();
    assert!(!record.notif_access, "written back to false (R15)");
    assert!(record.off, "the off choice survives the write-back");
    assert!(record.companion);
    assert_eq!(record.since, Some(42));
    assert_eq!(record.name.as_deref(), Some("Test Phone"));
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(companion::record_path(&state, "fake-serial")).unwrap(),
    )
    .unwrap();
    assert_eq!(raw["x_synthetic"], serde_json::json!(7), "{raw}");
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn setting_off_revokes_at_the_next_connection() {
    let fake = FakeAdb::new("revoke", "0");
    let state = state_dir("revoke");
    set_up_phone(&fake, &state, serde_json::json!({"notif_access": true}));
    fake.write("listeners", &format!("{OTHER}:{LISTENER_FULL}\n"));
    fake.write("listener_lag", "2");
    let (setup, notes) = recording_setup(&state);
    // A lagging read-back: the first two reads after the call still list it.
    let prepared = setup.prepare(&fake.adb(), false).await;
    assert_eq!(prepared.notif_note, None);
    assert_eq!(fake.cmd_calls(), [DISALLOW]);
    assert!(
        !notif_access(&state),
        "false once the read-back shows it absent"
    );
    assert_eq!(fake.listeners(), OTHER, "the other listener stays");
    assert!(notes.lock().unwrap().is_empty());
    // Off and not recorded: nothing more.
    setup.prepare(&fake.adb(), false).await;
    assert_eq!(fake.cmd_calls().len(), 1);
    let _ = std::fs::remove_dir_all(&state);
}

/// A failed or unreadable read never moves the record: an unconfirmed revoke keeps it true, so
/// the next connection tries again.
#[tokio::test]
async fn unreadable_list_never_moves_the_record() {
    let fake = FakeAdb::new("revoke-unread", "0");
    let state = state_dir("revoke-unread");
    set_up_phone(&fake, &state, serde_json::json!({"notif_access": true}));
    fake.write("settings_fail", "");
    let (setup, _notes) = recording_setup(&state);
    let t0 = Instant::now();
    setup.prepare(&fake.adb(), false).await;
    assert!(t0.elapsed() < Duration::from_millis(5500));
    assert_eq!(fake.cmd_calls(), [DISALLOW]);
    assert!(notif_access(&state), "unconfirmed: the record stays true");
    // A failing disallow keeps it too (the phone still lists it).
    std::fs::remove_file(fake.dir.join("settings_fail")).unwrap();
    fake.write("listeners", &format!("{LISTENER_FULL}\n"));
    fake.write("disallow_fail", "");
    setup.prepare(&fake.adb(), false).await;
    assert_eq!(fake.cmd_calls(), [DISALLOW, DISALLOW]);
    assert!(notif_access(&state));
    let _ = std::fs::remove_dir_all(&state);
}

/// Recorded true but gone from the phone (removed there by hand, or a grant that never
/// landed): the setting decides, so it is granted again, with the notice.
#[tokio::test]
async fn recorded_but_not_listed_is_granted_again_with_the_notice() {
    let fake = FakeAdb::new("recorded", "0");
    let state = state_dir("recorded");
    set_up_phone(&fake, &state, serde_json::json!({"notif_access": true}));
    fake.write("listeners", &format!("{OTHER}\n"));
    let (setup, notes) = recording_setup(&state);
    let prepared = prepare(&setup, &fake, true).await;
    assert_eq!(prepared.notif_note, None);
    assert_eq!(fake.cmd_calls(), [ALLOW]);
    assert_eq!(fake.listeners(), format!("{OTHER}:{LISTENER_FULL}"));
    assert!(notif_access(&state));
    assert_eq!(*notes.lock().unwrap(), vec![notif_notice("Test Phone")]);
    let _ = std::fs::remove_dir_all(&state);
}

/// A connection that installs the companion on a phone Lantern set up and that still says so
/// (the companion was removed by hand): no setup notice is shown, so the confirmed grant shows
/// the notifications notice.
#[tokio::test]
async fn fresh_install_on_a_recorded_phone_grants_with_the_notice() {
    let fake = FakeAdb::new("regrant", "0");
    let state = state_dir("regrant");
    set_up_phone(&fake, &state, serde_json::json!({"notif_access": true}));
    std::fs::remove_file(fake.dir.join("pm_path")).unwrap(); // not installed
    let (setup, notes) = recording_setup(&state);
    let prepared = prepare(&setup, &fake, true).await;
    assert_eq!(prepared.install, Some(Install::Installed));
    assert_eq!(prepared.notif_note, None);
    assert_eq!(fake.cmd_calls(), [ALLOW]);
    assert!(notif_access(&state));
    assert_eq!(*notes.lock().unwrap(), vec![notif_notice("Test Phone")]);
    let _ = std::fs::remove_dir_all(&state);
}

/// A fresh install on a phone set up before and then undone (its record kept, switched off):
/// this connection shows the setup notice, which already mentions notifications, and nothing
/// else.
#[tokio::test]
async fn fresh_install_on_a_phone_set_up_before_shows_the_setup_notice_only() {
    let fake = FakeAdb::new("resetup", "0");
    let state = state_dir("resetup");
    set_up_phone(
        &fake,
        &state,
        serde_json::json!({"companion": false, "off": true, "notif_access": false}),
    );
    std::fs::remove_file(fake.dir.join("pm_path")).unwrap(); // undone: not installed
    let (setup, notes) = recording_setup(&state);
    let prepared = prepare(&setup, &fake, true).await;
    assert_eq!(prepared.install, Some(Install::Installed));
    assert_eq!(prepared.notif_note, None);
    assert_eq!(fake.cmd_calls(), [ALLOW]);
    assert!(notif_access(&state));
    let notes = notes.lock().unwrap().clone();
    assert_eq!(notes.len(), 1, "{notes:#?}");
    assert_eq!(notes[0].0, "Lantern set up your phone");
    assert!(
        notes[0]
            .1
            .contains("It can also show the phone's notifications here"),
        "{notes:#?}"
    );
    let _ = std::fs::remove_dir_all(&state);
}

/// Off then on again: the revoke clears the record, and the next grant tells him again.
#[tokio::test]
async fn off_and_on_again_shows_the_notice_again() {
    let fake = FakeAdb::new("offon", "0");
    let state = state_dir("offon");
    set_up_phone(&fake, &state, serde_json::json!({}));
    fake.write("listeners", &format!("{OTHER}\n"));
    let (setup, notes) = recording_setup(&state);
    prepare(&setup, &fake, true).await;
    assert_eq!(notes.lock().unwrap().len(), 1);
    prepare(&setup, &fake, false).await;
    assert!(!notif_access(&state));
    assert_eq!(fake.listeners(), OTHER);
    assert_eq!(notes.lock().unwrap().len(), 1, "a revoke tells nothing");
    prepare(&setup, &fake, true).await;
    assert!(notif_access(&state));
    assert_eq!(fake.cmd_calls(), [ALLOW, DISALLOW, ALLOW]);
    let notice = notif_notice("Test Phone");
    assert_eq!(*notes.lock().unwrap(), vec![notice.clone(), notice]);
    let _ = std::fs::remove_dir_all(&state);
}

/// Setting on, list unreadable: nothing changes on the phone or in the record, and the note
/// says the access is not confirmed.
#[tokio::test]
async fn unreadable_list_with_the_setting_on_changes_nothing() {
    for recorded in [false, true] {
        let fake = FakeAdb::new("grant-unread", "0");
        let state = state_dir("grant-unread");
        set_up_phone(&fake, &state, serde_json::json!({"notif_access": recorded}));
        fake.write("settings_fail", "");
        let (setup, notes) = recording_setup(&state);
        let prepared = prepare(&setup, &fake, true).await;
        assert_eq!(
            prepared.notif_note.as_deref(),
            Some("notification access not confirmed")
        );
        assert!(fake.cmd_calls().is_empty(), "{:#?}", fake.calls());
        assert_eq!(notif_access(&state), recorded);
        assert!(notes.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&state);
    }
}

/// Setting off, not listed, recorded true (removed on the phone): the record is cleared with
/// nothing done on the phone.
#[tokio::test]
async fn off_and_not_listed_forgets_the_record() {
    let fake = FakeAdb::new("forget", "0");
    let state = state_dir("forget");
    set_up_phone(&fake, &state, serde_json::json!({"notif_access": true}));
    fake.write("listeners", &format!("{OTHER}\n"));
    let (setup, _notes) = recording_setup(&state);
    let prepared = prepare(&setup, &fake, false).await;
    assert_eq!(prepared.notif_note, None);
    assert!(fake.cmd_calls().is_empty(), "{:#?}", fake.calls());
    assert!(!notif_access(&state));
    assert_eq!(fake.listeners(), OTHER);
    let _ = std::fs::remove_dir_all(&state);
}

/// Setting off and listed though not recorded (a grant whose result was lost): revoked.
#[tokio::test]
async fn off_and_listed_unrecorded_is_revoked() {
    let fake = FakeAdb::new("revoke-unrec", "0");
    let state = state_dir("revoke-unrec");
    set_up_phone(&fake, &state, serde_json::json!({}));
    fake.write("listeners", &format!("{OTHER}:{LISTENER}\n"));
    let (setup, _notes) = recording_setup(&state);
    prepare(&setup, &fake, false).await;
    assert_eq!(fake.cmd_calls(), [DISALLOW]);
    assert_eq!(fake.listeners(), OTHER);
    assert!(!notif_access(&state));
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn no_companion_no_grant() {
    let fake = FakeAdb::new("no-comp", "0");
    fake.write(
        "install_results",
        &"Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]\n".repeat(4),
    );
    let state = state_dir("no-comp");
    let (setup, _notes) = recording_setup(&state);
    let prepared = setup.prepare(&fake.adb(), true).await;
    assert_eq!(prepared.install, None);
    assert_eq!(
        prepared.notif_note.as_deref(),
        Some("companion unavailable")
    );
    assert!(fake.cmd_calls().is_empty(), "{:#?}", fake.calls());
    assert!(!fake.calls().iter().any(|c| c == READ));
    // With the setting off there is no note.
    assert_eq!(setup.prepare(&fake.adb(), false).await.notif_note, None);
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn undo_removes_access_when_recorded_or_listed() {
    for (tag, recorded, listed) in [
        ("rec", true, false),
        ("list", false, true),
        ("both", true, true),
    ] {
        let fake = FakeAdb::new(&format!("undo-notif-{tag}"), "0");
        let state = state_dir(&format!("undo-notif-{tag}"));
        set_up_phone(&fake, &state, serde_json::json!({"notif_access": recorded}));
        let list = if listed {
            format!("{OTHER}:{LISTENER}\n")
        } else {
            format!("{OTHER}\n")
        };
        fake.write("listeners", &list);
        let (ok, out) = run_undo(&fake, &state).await;
        let calls = fake.calls();
        assert!(ok, "{tag}: {out}\n{calls:#?}");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 6, "{out}");
        assert!(lines[0].starts_with("helper --forget: "), "{out}");
        assert_eq!(lines[1], "notifications: access removed", "{tag}: {out}");
        assert!(lines[2].starts_with("companion: "), "{out}");
        // Before the uninstall, after --forget.
        let forget = position(&calls, forget_call).unwrap();
        let disallow = position(&calls, |c| c == DISALLOW).expect("no disallow");
        let uninstall = position(&calls, |c| c.contains(" pm uninstall ")).unwrap();
        assert!(forget < disallow && disallow < uninstall, "{calls:#?}");
        assert_eq!(fake.listeners(), OTHER, "{tag}");
        let record = read_record(&state, "fake-serial").unwrap();
        assert!(
            !record.notif_access && record.off && !record.companion,
            "{record:?}"
        );
        let _ = std::fs::remove_dir_all(&state);
    }
}

#[tokio::test]
async fn undo_without_access_says_not_granted() {
    let fake = FakeAdb::new("undo-notif-none", "0");
    let state = state_dir("undo-notif-none");
    set_up_phone(&fake, &state, serde_json::json!({}));
    let (ok, out) = run_undo(&fake, &state).await;
    assert!(ok, "{out}");
    assert_eq!(
        out.lines().nth(1),
        Some("notifications: not granted"),
        "{out}"
    );
    assert!(fake.cmd_calls().is_empty(), "{:#?}", fake.calls());
    let _ = std::fs::remove_dir_all(&state);
}

/// The undo step reports a failure honestly: a failing disallow (or one it can't confirm) is a
/// failed phone step, and the record keeps `notif_access` and `companion`.
#[tokio::test]
async fn undo_reports_a_failed_removal() {
    let fake = FakeAdb::new("undo-notif-fail", "0");
    let state = state_dir("undo-notif-fail");
    set_up_phone(&fake, &state, serde_json::json!({"notif_access": true}));
    fake.write("listeners", &format!("{LISTENER_FULL}\n"));
    fake.write("disallow_fail", "");
    let (ok, out) = run_undo(&fake, &state).await;
    assert!(!ok, "{out}");
    assert_eq!(
        out.lines().nth(1),
        Some("notifications: FAILED: disallow_listener: Error: synthetic failure"),
        "{out}"
    );
    assert_eq!(
        out.lines().last(),
        Some("device record: kept, switched off (phone steps failed)")
    );
    let record = read_record(&state, "fake-serial").unwrap();
    assert!(record.notif_access && record.companion, "{record:?}");
    // Unreadable: it still tries, and says it could not confirm.
    std::fs::remove_file(fake.dir.join("disallow_fail")).unwrap();
    fake.write("settings_fail", "");
    fake.installed(&companion::companion_sha());
    let (ok, out) = run_undo(&fake, &state).await;
    assert!(!ok, "{out}");
    assert_eq!(
        out.lines().nth(1),
        Some("notifications: FAILED: removal not confirmed"),
        "{out}"
    );
    assert!(read_record(&state, "fake-serial").unwrap().notif_access);
    let _ = std::fs::remove_dir_all(&state);
}

#[test]
fn set_notif_access_writes_through_the_record() {
    let state = state_dir("set-notif");
    assert!(set_notif_access(&state, "fake-serial", true).unwrap());
    assert!(read_record(&state, "fake-serial").unwrap().notif_access);
    let _ = std::fs::remove_dir_all(&state);
}

/// The `notifications` setting reaches the helper's hello through `start` and
/// `start_with_companion` (and `prepare` sees it too); on, the hello is the v1 hello.
#[tokio::test]
async fn notifications_setting_reaches_the_hello() {
    fn keys(payload: &[u8]) -> serde_json::Map<String, serde_json::Value> {
        let value: serde_json::Value = serde_json::from_slice(payload).unwrap();
        value.as_object().unwrap().clone()
    }
    let off = HelloOpts {
        notifications: false,
        ..HelloOpts::default()
    };
    for (tag, opts) in [("on", HelloOpts::default()), ("off", off)] {
        // start
        let fake = FakeAdb::new(&format!("hello-{tag}"), "0");
        let helper = answering_helper(&fake);
        let session = tokio::time::timeout(Duration::from_secs(15), start(&fake.adb(), opts))
            .await
            .expect("start within 15 s")
            .expect("start");
        let (_socket, hello) = helper.await.unwrap();
        session.close().await;
        wait_dead(fake.helper_pid()).await;
        let hello = keys(&hello);
        if opts.notifications {
            let mut names: Vec<&str> = hello.keys().map(String::as_str).collect();
            names.sort_unstable();
            assert_eq!(names, ["t", "token", "version"], "the v1 hello: {hello:?}");
        } else {
            assert_eq!(
                hello["notifications"],
                serde_json::json!(false),
                "{hello:?}"
            );
        }

        // start_with_companion: the hello and `prepare` (a granted phone is revoked when off).
        let fake = FakeAdb::new(&format!("hello-comp-{tag}"), "0");
        let state = state_dir(&format!("hello-comp-{tag}"));
        set_up_phone(&fake, &state, serde_json::json!({"notif_access": true}));
        fake.write("listeners", &format!("{OTHER}:{LISTENER_FULL}\n"));
        let helper = answering_helper(&fake);
        let (setup, _notes) = recording_setup(&state);
        let session = tokio::time::timeout(
            Duration::from_secs(15),
            start_with_companion(&fake.adb(), &setup, move || opts),
        )
        .await
        .expect("start within 15 s")
        .expect("start_with_companion");
        let (_socket, comp_hello) = helper.await.unwrap();
        session.close().await;
        wait_dead(fake.helper_pid()).await;
        let comp_hello = keys(&comp_hello);
        assert_eq!(
            comp_hello.get("notifications"),
            hello.get("notifications"),
            "{tag}: {comp_hello:?}"
        );
        if opts.notifications {
            assert!(fake.cmd_calls().is_empty(), "{:#?}", fake.calls());
        } else {
            assert_eq!(fake.cmd_calls(), [DISALLOW], "prepare saw the setting off");
        }
        let _ = std::fs::remove_dir_all(&state);
    }
}

/// M4: the `notifications` setting is read where it is used, not when the start begins. Switched
/// off while the start is held in the companion update: nothing is granted, no "now shows"
/// notice is shown, and the hello says notifications off.
#[tokio::test]
async fn setting_switched_off_during_the_install_grants_nothing_and_says_off() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let fake = FakeAdb::new("m4-off", "0");
    let state = state_dir("m4-off");
    set_up_phone(&fake, &state, serde_json::json!({}));
    // An older companion: the start updates it (and the update is held).
    fake.write("apk_sha", &format!("{}  {BASE_APK}\n", "0".repeat(64)));
    fake.write("install_hold", "");
    fake.write("listeners", &format!("{OTHER}\n"));
    let helper = answering_helper(&fake);
    let (setup, notes) = recording_setup(&state);
    let on = AtomicBool::new(true);
    let opts = || HelloOpts {
        notifications: on.load(Ordering::SeqCst),
        ..HelloOpts::default()
    };
    let adb = fake.adb();
    let mut fut = Box::pin(start_with_companion(&adb, &setup, opts));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        tokio::select! {
            _ = &mut fut => panic!("the start finished before the install"),
            _ = tokio::time::sleep(Duration::from_millis(10)) => {
                if fake.calls().iter().any(|c| c.contains(" pm install ")) {
                    break;
                }
                assert!(Instant::now() < deadline, "no install: {:#?}", fake.calls());
            }
        }
    }
    // He switches notifications off while the install runs.
    on.store(false, Ordering::SeqCst);
    std::fs::remove_file(fake.dir.join("install_hold")).unwrap();
    let session = tokio::time::timeout(Duration::from_secs(15), fut)
        .await
        .expect("start within 15 s")
        .expect("start_with_companion");
    let (_socket, hello) = helper.await.unwrap();
    session.close().await;
    wait_dead(fake.helper_pid()).await;
    assert!(
        fake.cmd_calls().is_empty(),
        "nothing granted: {:#?}",
        fake.calls()
    );
    assert!(!notif_access(&state), "no access recorded");
    assert!(
        !notes
            .lock()
            .unwrap()
            .iter()
            .any(|n| *n == notif_notice("Test Phone")),
        "no \"now shows\" notice"
    );
    let hello: serde_json::Value = serde_json::from_slice(&hello).unwrap();
    assert_eq!(hello["notifications"], serde_json::json!(false), "{hello}");
    let _ = std::fs::remove_dir_all(&state);
}

/// Item 8 (DAY-4, rule (q)): the phone's record file exists but does not parse. Remove's step
/// (and `lantern undo-setup`, the same `run_steps`) still tries the wallet delete and prints its
/// outcome, not `saved PIN: none`; a missing record file still prints `none` and never reaches
/// the wallet.
#[tokio::test]
async fn undo_with_an_unreadable_record_still_tries_the_delete() {
    for (outcome, want) in [
        (Ok(1), "saved PIN: forgotten"),
        (
            Err("wallet locked".to_owned()),
            "saved PIN: FAILED: wallet locked",
        ),
    ] {
        let fake = FakeAdb::new("undo-broken", "0");
        fake.installed(&companion::companion_sha());
        let state = state_dir("undo-broken");
        assert!(record_setup(&state, "fake-serial", Install::Installed).unwrap());
        let path = companion::record_path(&state, "fake-serial");
        std::fs::write(&path, "{ not json").unwrap();
        assert!(read_record(&state, "fake-serial").is_none(), "unreadable");
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = calls.clone();
        let forget_pin = move |serial: String| -> BoxFuture<'static, Result<usize, String>> {
            seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            assert_eq!(serial, "fake-serial");
            let outcome = outcome.clone();
            Box::pin(async move { outcome })
        };
        let (_ok, out) = run_undo_with(&fake, &state, &forget_pin).await;
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1, "{out}");
        assert_eq!(out.lines().nth(4), Some(want), "{out}");
        let _ = std::fs::remove_dir_all(&state);
    }
    // No record file at all: `none`, and the wallet is never asked.
    let fake = FakeAdb::new("undo-norecord", "0");
    fake.installed(&companion::companion_sha());
    let state = state_dir("undo-norecord");
    let (_ok, out) = run_undo_with(&fake, &state, &never_wallet).await;
    assert_eq!(out.lines().nth(4), Some("saved PIN: none"), "{out}");
    let _ = std::fs::remove_dir_all(&state);
}
