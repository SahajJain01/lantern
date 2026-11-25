use super::*;

fn env() -> Env {
    Env {
        explicit: None,
        path: None,
        home: None,
        android_home: None,
        sdk_root: None,
    }
}

fn paths(list: &[(PathBuf, Source)]) -> Vec<(String, Source)> {
    list.iter()
        .map(|(p, s)| (p.display().to_string(), *s))
        .collect()
}

#[test]
fn candidates_follow_the_order() {
    let env = Env {
        path: Some("/a:/b".into()),
        home: Some("/h".into()),
        android_home: Some("/s".into()),
        ..env()
    };
    let want: Vec<(String, Source)> = [
        ("/a/adb", Source::Path),
        ("/b/adb", Source::Path),
        ("/s/platform-tools/adb", Source::Fallback),
        ("/h/.local/bin/adb", Source::Fallback),
        ("/h/Android/Sdk/platform-tools/adb", Source::Fallback),
        ("/usr/lib/android-sdk/platform-tools/adb", Source::Fallback),
        ("/opt/android-sdk/platform-tools/adb", Source::Fallback),
    ]
    .iter()
    .map(|(p, s)| (p.to_string(), *s))
    .collect();
    assert_eq!(paths(&candidates(&env)), want);
}

#[test]
fn sdk_root_follows_android_home() {
    let env = Env {
        android_home: Some("/s".into()),
        sdk_root: Some("/r".into()),
        ..env()
    };
    let got = paths(&candidates(&env));
    assert_eq!(got[0], ("/s/platform-tools/adb".into(), Source::Fallback));
    assert_eq!(got[1], ("/r/platform-tools/adb".into(), Source::Fallback));
}

#[test]
fn explicit_is_the_only_candidate() {
    let env = Env {
        explicit: Some("/x/adb".into()),
        path: Some("/a:/b".into()),
        home: Some("/h".into()),
        android_home: Some("/s".into()),
        sdk_root: Some("/r".into()),
    };
    assert_eq!(
        paths(&candidates(&env)),
        [("/x/adb".to_string(), Source::Explicit)]
    );
    // Authoritative: nothing else is tried, even when the explicit path is unusable.
    assert_eq!(resolve(&env, |_| false), None);
    assert_eq!(resolve(&env, |p| p != Path::new("/x/adb")), None);
}

/// A bare `LANTERN_ADB=adb` would be checked as a file in the working directory but run by
/// `Command::new` through a PATH search; it is pinned to `./adb` so the checked file is the run
/// one. A value with a slash (relative or absolute) is already a path to `Command` and is kept.
#[test]
fn explicit_without_a_slash_is_the_working_directory_file() {
    let bare = Env {
        explicit: Some("adb".into()),
        path: Some("/a".into()),
        ..env()
    };
    assert_eq!(
        paths(&candidates(&bare)),
        [("./adb".to_string(), Source::Explicit)]
    );
    for kept in ["bin/adb", "/x/adb", "./adb"] {
        let with = Env {
            explicit: Some(kept.into()),
            ..env()
        };
        assert_eq!(
            paths(&candidates(&with)),
            [(kept.to_string(), Source::Explicit)]
        );
    }
}

/// Missing bare `LANTERN_ADB=adb`: the spawn gets `./adb` too, never a PATH lookup of `adb`.
#[test]
fn locator_never_spawns_a_bare_explicit_name() {
    let dir = scratch("bare");
    let env = Env {
        explicit: Some("lantern-no-such-adb".into()),
        ..path_env(&[&dir])
    };
    let program = Locator::new().program_with(&env);
    assert_eq!(program, OsString::from("./lantern-no-such-adb"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn empty_and_relative_path_entries_are_skipped() {
    let env = Env {
        path: Some(":rel:/a".into()),
        ..env()
    };
    let from_path: Vec<_> = paths(&candidates(&env))
        .into_iter()
        .filter(|(_, s)| *s == Source::Path)
        .collect();
    assert_eq!(from_path, [("/a/adb".to_string(), Source::Path)]);
}

#[test]
fn home_local_bin_when_path_has_none() {
    let env = Env {
        path: Some("/usr/bin:/bin".into()),
        home: Some("/h".into()),
        ..env()
    };
    let found = resolve(&env, |p| p == Path::new("/h/.local/bin/adb"));
    assert_eq!(
        found,
        Some((PathBuf::from("/h/.local/bin/adb"), Source::Fallback))
    );
}

fn scratch(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lantern-adb-locate-{tag}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_exec(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A path-only `Env` over `dirs`: no home, no SDK, so only these dirs (and the fixed system
/// fallbacks, which don't hold adb on a test host) are searched.
fn path_env(dirs: &[&Path]) -> Env {
    Env {
        path: Some(std::env::join_paths(dirs).unwrap()),
        ..env()
    }
}

#[test]
fn locator_reresolves_when_the_cached_file_goes() {
    let dir = scratch("reresolve");
    let (one, two) = (dir.join("one"), dir.join("two"));
    std::fs::create_dir_all(&one).unwrap();
    std::fs::create_dir_all(&two).unwrap();
    let env = path_env(&[&one, &two]);
    let locator = Locator::new();
    write_exec(&one.join("adb"));
    assert_eq!(locator.program_with(&env), one.join("adb").into_os_string());
    std::fs::remove_file(one.join("adb")).unwrap();
    write_exec(&two.join("adb"));
    assert_eq!(locator.program_with(&env), two.join("adb").into_os_string());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Log capture for this test binary: one global subscriber, installed once, whose writer appends
/// to the calling thread's capture buffer (and drops output on threads with none). A scoped
/// `with_default` subscriber is not enough: a callsite first hit on another test thread while no
/// subscriber existed caches `Interest::never`, and `rebuild_interest_cache` doesn't reliably undo
/// it, so the capture tests flaked. With a global default every callsite is always enabled.
mod capture {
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
                .with_ansi(false)
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .expect("no other global subscriber in this test binary");
        });
    }

    /// Runs `f` with this thread's log output captured into `Log`.
    pub(super) fn logs<R>(f: impl FnOnce(&Log) -> R) -> R {
        install();
        let log = Log::default();
        BUF.with(|b| *b.borrow_mut() = Some(log.0.clone()));
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                BUF.with(|b| *b.borrow_mut() = None);
            }
        }
        let _reset = Reset;
        f(&log)
    }

    /// The captured output so far.
    #[derive(Clone, Default)]
    pub(super) struct Log(Arc<Mutex<Vec<u8>>>);

    impl Log {
        pub(super) fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
        pub(super) fn count(&self, level: &str, needle: &str) -> usize {
            self.text()
                .lines()
                .filter(|l| l.contains(level) && l.contains(needle))
                .count()
        }
    }
}

#[test]
fn locator_logs_missing_once() {
    let dir = scratch("missing");
    let env = path_env(&[&dir]);
    capture::logs(|buf| {
        let locator = Locator::new();
        for _ in 0..3 {
            assert_eq!(locator.program_with(&env), OsString::from("adb"));
        }
        assert_eq!(buf.count("ERROR", "adb not found"), 1, "{}", buf.text());
        let text = buf.text();
        assert!(
            text.contains(
                "adb not found; Lantern can't see phones. Install adb or set \
                 LANTERN_ADB=/path/to/adb (searched: "
            ),
            "{text}"
        );
        assert!(
            text.contains(&dir.join("adb").display().to_string()),
            "{text}"
        );
        write_exec(&dir.join("adb"));
        assert_eq!(locator.program_with(&env), dir.join("adb").into_os_string());
        assert_eq!(locator.program_with(&env), dir.join("adb").into_os_string());
        assert_eq!(buf.count("INFO", "adb found"), 1, "{}", buf.text());
        assert_eq!(buf.count("ERROR", "adb not found"), 1, "{}", buf.text());
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// `LANTERN_ADB` set but unusable: one error naming it, and the spawn gets that value (never a
/// PATH lookup of `adb`), so nothing else can run.
#[test]
fn locator_with_a_bad_explicit_never_falls_back() {
    let dir = scratch("explicit");
    write_exec(&dir.join("adb"));
    let missing = dir.join("no-adb");
    let env = Env {
        explicit: Some(missing.clone().into_os_string()),
        ..path_env(&[&dir])
    };
    let buf = capture::logs(|buf| {
        let locator = Locator::new();
        for _ in 0..3 {
            assert_eq!(locator.program_with(&env), missing.clone().into_os_string());
        }
        buf.clone()
    });
    let want = format!(
        "LANTERN_ADB={} is not an executable file",
        missing.display()
    );
    assert_eq!(buf.count("ERROR", &want), 1, "{}", buf.text());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn is_executable_rejects_dirs_and_plain_files() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("exec");
    let plain = dir.join("plain");
    std::fs::write(&plain, "x").unwrap();
    std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();
    let exec = dir.join("exec");
    write_exec(&exec);
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(is_executable(&exec));
    assert!(!is_executable(&plain));
    assert!(!is_executable(&sub));
    assert!(!is_executable(&dir.join("absent")));
    let _ = std::fs::remove_dir_all(&dir);
}
