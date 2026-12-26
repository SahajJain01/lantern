//! The shared echo canceller: one `pipewire -c <runtime_dir>/lantern/echo-cancel.conf` client
//! child (Decision 7) started by the first capture that wants it and ended with the last.
//! `tools/audio_leak.py` measures with the same text (its self-test compares the two).

use std::ffi::OsStr;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use super::child::Child;

use super::{child, AudioConfig, Programs};

/// The conf between the markers is `echo_conf()`, byte for byte.
const SOURCE: &str = r#"// BEGIN ECHO CONF
context.properties = { log.level = 2 }
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [
  { name = libpipewire-module-rt args = { } flags = [ ifexists nofail ] }
  { name = libpipewire-module-protocol-native }
  { name = libpipewire-module-client-node }
  { name = libpipewire-module-adapter }
  { name = libpipewire-module-echo-cancel
    args = {
      library.name = aec/libspa-aec-webrtc
      monitor.mode = true
      aec.args = { webrtc.gain_control = false }
      capture.props = { node.name = "lantern.echo-cancel.capture" node.passive = true }
      source.props = { node.name = "lantern.echo-cancel.source" node.description = "Lantern echo cancel" priority.session = 0 }
      sink.props = { node.name = "lantern.echo-cancel.reference" node.passive = true }
    }
  }
]
// END ECHO CONF
"#;

/// The echo canceller's `pipewire` client configuration.
pub fn echo_conf() -> &'static str {
    let (_, rest) = SOURCE
        .split_once("// BEGIN ECHO CONF\n")
        .expect("the begin marker");
    let (conf, _) = rest.split_once("// END ECHO CONF").expect("the end marker");
    conf
}

/// The canceller child and how many captures use it.
pub(super) struct Echo {
    programs: Programs,
    conf_path: PathBuf,
    inner: Mutex<Inner>,
    gate: tokio::sync::Mutex<()>,
}

struct Inner {
    users: usize,
    child: Option<Child>,
}

/// One capture's use of the canceller; dropping the last ends the child.
pub(super) struct Lease(Arc<Echo>);

impl Echo {
    pub(super) fn new(config: &AudioConfig) -> Self {
        Echo {
            programs: config.programs.clone(),
            conf_path: config.runtime_dir.join("lantern").join("echo-cancel.conf"),
            inner: Mutex::new(Inner {
                users: 0,
                child: None,
            }),
            gate: tokio::sync::Mutex::new(()),
        }
    }

    /// Joins the canceller, starting it (conf rewritten) when none runs. Starts are serialized
    /// by `gate`; the lease exists before the spawn is awaited, so a capture aborted meanwhile
    /// gives its use back (and a child that arrives for nobody is dropped, i.e. killed).
    pub(super) async fn acquire(self: &Arc<Self>) -> io::Result<Lease> {
        let _gate = self.gate.lock().await;
        let lease = {
            let mut inner = self.inner.lock().unwrap();
            inner.users += 1;
            Lease(self.clone())
        };
        let running = {
            let mut inner = self.inner.lock().unwrap();
            // A canceller that died on its own is started again.
            match inner.child.as_mut() {
                Some(child) => matches!(child.try_wait(), Ok(None)),
                None => false,
            }
        };
        if !running {
            write_conf(&self.conf_path)?;
            let args = [OsStr::new("-c"), self.conf_path.as_os_str()];
            let child =
                child::spawn(&self.programs.pipewire, args, Stdio::null(), Stdio::null()).await?;
            let mut inner = self.inner.lock().unwrap();
            tracing::debug!(users = inner.users, "audio: echo canceller started");
            inner.child = Some(child);
        }
        Ok(lease)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut inner = self.0.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.users = inner.users.saturating_sub(1);
        if inner.users == 0 {
            if let Some(mut child) = inner.child.take() {
                // Dropped right after: kill_on_drop; the runtime reaps it.
                let _ = child.start_kill();
                tracing::debug!("audio: echo canceller stopped");
            }
        }
    }
}

/// Writes the conf (mode 0600, the dir 0700), replacing what was there.
fn write_conf(path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(echo_conf().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::super::stubs::{self, alive, meta, pump, rt, wait, Stubs};
    use super::super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    /// The plan's block (Decision 7), verbatim.
    const PLAN: &str = "context.properties = { log.level = 2 }
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [
  { name = libpipewire-module-rt args = { } flags = [ ifexists nofail ] }
  { name = libpipewire-module-protocol-native }
  { name = libpipewire-module-client-node }
  { name = libpipewire-module-adapter }
  { name = libpipewire-module-echo-cancel
    args = {
      library.name = aec/libspa-aec-webrtc
      monitor.mode = true
      aec.args = { webrtc.gain_control = false }
      capture.props = { node.name = \"lantern.echo-cancel.capture\" node.passive = true }
      source.props = { node.name = \"lantern.echo-cancel.source\" node.description = \"Lantern echo cancel\" priority.session = 0 }
      sink.props = { node.name = \"lantern.echo-cancel.reference\" node.passive = true }
    }
  }
]
";

    #[test]
    fn echo_conf_is_the_plans_block() {
        assert_eq!(echo_conf(), PLAN);
        assert!(echo_conf().contains(EC_SOURCE));
    }

    fn mic() -> Arc<dyn MicOut> {
        Arc::new(stubs::Mic::default())
    }

    #[test]
    fn echo_starts_with_the_first_capture_and_stops_with_the_last() {
        let stubs = Stubs::new();
        stubs.write("default-source", "alsa_input.x\n");
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            audio.opened(4, meta());
            audio.recording(3, true, true, mic(), Instant::now());
            audio.recording(4, true, true, mic(), Instant::now());
            let both = pump(&mut audio, Duration::from_secs(5), |a| {
                a.state(3).capture == PcState::Running && a.state(4).capture == PcState::Running
            })
            .await;
            assert!(both, "{:?} {:?}", audio.state(3), audio.state(4));
            assert_eq!(audio.state(3).echo, Some(EchoUse::On));
            assert_eq!(audio.state(4).echo, Some(EchoUse::On));
            assert_eq!(stubs.pipewire_pids().len(), 1, "one canceller for both");
            let conf = String::from_utf8(stubs.read("conf-path").unwrap()).unwrap();
            assert_eq!(
                std::path::Path::new(&conf),
                stubs.dir.join("run/lantern/echo-cancel.conf")
            );
            assert_eq!(std::fs::read_to_string(&conf).unwrap(), echo_conf());
            let mode = std::fs::metadata(&conf).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
            let two = wait(Duration::from_secs(5), || stubs.all_argv().len() == 2).await;
            assert!(
                two,
                "starts {} argv {:?} dir {:?}",
                stubs.starts(),
                stubs.all_argv(),
                std::fs::read_dir(&stubs.dir)
                    .unwrap()
                    .map(|e| e.unwrap().file_name())
                    .collect::<Vec<_>>()
            );
            for argv in stubs.all_argv() {
                let at = argv.iter().position(|a| a == "--target").expect("a target");
                assert_eq!(argv[at + 1], EC_SOURCE);
            }
            let pw = stubs.pipewire_pids()[0];
            audio.recording(3, false, true, mic(), Instant::now());
            pump(&mut audio, Duration::from_millis(200), |_| false).await;
            assert!(
                alive(pw),
                "the canceller ended while a capture still uses it"
            );
            audio.recording(4, false, true, mic(), Instant::now());
            assert!(
                wait(Duration::from_secs(1), || !alive(pw)).await,
                "canceller left"
            );
            stubs.assert_no_monitor();
        });
    }

    /// The conf is rewritten at each canceller start with mode 0600, also over an existing file
    /// with other text and mode 0644; an existing `lantern/` dir keeps its mode.
    #[test]
    fn conf_is_rewritten_0600_at_each_start() {
        let stubs = Stubs::new();
        stubs.write("default-source", "alsa_input.x\n");
        let dir = stubs.dir.join("run/lantern");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o750)).unwrap();
        let conf = dir.join("echo-cancel.conf");
        let spoil = || {
            std::fs::write(&conf, "context.modules = [ ]\nnot lantern's conf\n").unwrap();
            std::fs::set_permissions(&conf, std::fs::Permissions::from_mode(0o644)).unwrap();
        };
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            for round in 1..=2 {
                spoil();
                audio.recording(3, true, true, mic(), Instant::now());
                let on = pump(&mut audio, Duration::from_secs(5), |a| {
                    a.state(3).echo == Some(EchoUse::On)
                })
                .await;
                assert!(on, "round {round}: {:?}", audio.state(3));
                // The stub `sources` still lists round 1's source: wait for this round's pid.
                let n = wait(Duration::from_secs(5), || {
                    stubs.pipewire_pids().len() == round
                })
                .await;
                assert!(n, "round {round}: {:?}", stubs.pipewire_pids());
                assert_eq!(
                    std::fs::read_to_string(&conf).unwrap(),
                    echo_conf(),
                    "round {round}"
                );
                let mode = std::fs::metadata(&conf).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600, "round {round}");
                let pw = stubs.pipewire_pids()[round - 1];
                audio.recording(3, false, true, mic(), Instant::now());
                assert!(wait(Duration::from_secs(1), || !alive(pw)).await);
            }
            let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o750, "an existing dir's mode was changed");
        });
    }

    #[test]
    fn echo_not_ready_falls_back_to_the_default_source() {
        let stubs = Stubs::new();
        stubs.write("default-source", "alsa_input.x\n");
        stubs.write("no-ec", "");
        rt().block_on(async {
            let mut config = stubs.config();
            config.ec_ready = Duration::from_millis(300);
            let mut audio = Audio::new(config);
            audio.opened(3, meta());
            let t0 = Instant::now();
            audio.recording(3, true, true, mic(), Instant::now());
            let running = pump(&mut audio, Duration::from_secs(5), |a| {
                a.state(3).capture == PcState::Running
            })
            .await;
            assert!(running, "{:?}", audio.state(3));
            assert!(t0.elapsed() >= Duration::from_millis(300));
            assert_eq!(audio.state(3).echo, Some(EchoUse::Unavailable));
            assert!(wait(Duration::from_secs(5), || stubs.argv(1).is_some()).await);
            let argv = stubs.argv(1).unwrap();
            assert!(!argv.contains(&"--target".to_string()), "{argv:?}");
            // The canceller was ended (under load it may be killed before its stub wrote a pid).
            let gone = wait(Duration::from_secs(1), || {
                stubs.pipewire_pids().iter().all(|p| !alive(*p))
            })
            .await;
            assert!(gone, "canceller left");
            stubs.assert_no_monitor();
        });
    }

    #[test]
    fn close_during_echo_wait_leaves_nothing() {
        let stubs = Stubs::new();
        stubs.write("default-source", "alsa_input.x\n");
        stubs.write("no-ec", "");
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            audio.recording(3, true, true, mic(), Instant::now());
            assert!(wait(Duration::from_secs(5), || !stubs.pipewire_pids().is_empty()).await);
            tokio::time::sleep(Duration::from_millis(100)).await;
            audio.close(3);
            pump(&mut audio, Duration::from_secs(1), |_| false).await;
            assert_eq!(stubs.starts(), 0, "a capture started after close");
            for pid in stubs.pids() {
                assert!(!alive(pid), "stub {pid} left");
            }
            assert_eq!(audio.state(3).capture, PcState::Idle);
        });
    }
}
