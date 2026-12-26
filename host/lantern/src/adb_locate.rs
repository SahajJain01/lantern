//! Finds the `adb` binary without relying on the PATH lanternd was started with.
//!
//! At boot the systemd user manager can start lanternd before the login session has put
//! `~/.local/bin` on PATH, so a bare `adb` spawn fails until lanternd restarts. The lookup order
//! is `LANTERN_ADB` (authoritative: when set, nothing else is tried), each absolute `PATH`
//! entry, then fixed SDK and home locations. The first regular executable file wins. The result
//! is cached while that file stays executable and re-resolved otherwise, so an adb installed or
//! moved later is picked up by the next spawn.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Where a candidate came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `LANTERN_ADB`.
    Explicit,
    /// An entry of `PATH`.
    Path,
    /// A fixed SDK or home location.
    Fallback,
}

/// The environment the lookup reads (a value, so tests need not touch the process env).
pub struct Env {
    /// `LANTERN_ADB`; an empty value counts as unset.
    pub explicit: Option<OsString>,
    pub path: Option<OsString>,
    pub home: Option<PathBuf>,
    pub android_home: Option<OsString>,
    pub sdk_root: Option<OsString>,
}

impl Env {
    pub fn from_process() -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        Self {
            explicit: var("LANTERN_ADB"),
            path: var("PATH"),
            home: dirs::home_dir(),
            android_home: var("ANDROID_HOME"),
            sdk_root: var("ANDROID_SDK_ROOT"),
        }
    }
}

/// `LANTERN_ADB` as the path that is both checked and run. A bare name (`adb`, no slash) would
/// be checked as a file in the working directory but run by `Command::new` through a PATH
/// search, so it is pinned to `./<name>`; any value with a slash is already a path to `Command`.
fn explicit_path(explicit: &OsString) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    if explicit.as_bytes().contains(&b'/') {
        PathBuf::from(explicit)
    } else {
        Path::new(".").join(explicit)
    }
}

/// Decision 1's order; with `explicit` set, only that path (Decision 2).
pub fn candidates(env: &Env) -> Vec<(PathBuf, Source)> {
    if let Some(explicit) = &env.explicit {
        return vec![(explicit_path(explicit), Source::Explicit)];
    }
    let mut list: Vec<(PathBuf, Source)> = Vec::new();
    let mut push = |path: PathBuf, source: Source| {
        if !list.iter().any(|(seen, _)| *seen == path) {
            list.push((path, source));
        }
    };
    if let Some(path) = &env.path {
        for dir in std::env::split_paths(path) {
            if dir.is_absolute() {
                push(dir.join("adb"), Source::Path);
            }
        }
    }
    for sdk in [&env.android_home, &env.sdk_root].into_iter().flatten() {
        if !sdk.is_empty() {
            push(
                Path::new(sdk).join("platform-tools").join("adb"),
                Source::Fallback,
            );
        }
    }
    if let Some(home) = &env.home {
        push(home.join(".local/bin/adb"), Source::Fallback);
        push(
            home.join("Android/Sdk/platform-tools/adb"),
            Source::Fallback,
        );
    }
    for fixed in [
        "/usr/lib/android-sdk/platform-tools/adb",
        "/opt/android-sdk/platform-tools/adb",
    ] {
        push(PathBuf::from(fixed), Source::Fallback);
    }
    list
}

/// First candidate for which `usable` holds.
pub fn resolve(env: &Env, usable: impl Fn(&Path) -> bool) -> Option<(PathBuf, Source)> {
    candidates(env).into_iter().find(|(path, _)| usable(path))
}

/// A regular file (after following symlinks) with an execute bit.
pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[derive(Default)]
struct State {
    found: Option<PathBuf>,
    missing_logged: bool,
}

/// Caches the resolved adb and logs its changes.
#[derive(Default)]
pub struct Locator {
    state: Mutex<State>,
}

impl Locator {
    pub fn new() -> Self {
        Self::default()
    }

    /// The cached path while still executable, else a fresh `resolve` with `env`. Logs `info`
    /// "adb found" (path, source) when the path changes, and `error` "adb not found …" once per
    /// missing stretch. Missing: returns `"adb"` (or, with `LANTERN_ADB` set, its path as
    /// checked, so no PATH lookup can run another adb), so the spawn error stays readable.
    pub fn program_with(&self, env: &Env) -> OsString {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(found) = &state.found {
            if is_executable(found) {
                return found.clone().into_os_string();
            }
        }
        match resolve(env, is_executable) {
            Some((path, source)) => {
                if state.found.as_ref() != Some(&path) {
                    tracing::info!(path = %path.display(), ?source, "adb found");
                }
                state.found = Some(path.clone());
                state.missing_logged = false;
                path.into_os_string()
            }
            None => {
                state.found = None;
                if !state.missing_logged {
                    state.missing_logged = true;
                    tracing::error!("{}", missing_message(env));
                }
                env.explicit
                    .as_ref()
                    .map(|explicit| explicit_path(explicit).into_os_string())
                    .unwrap_or_else(|| "adb".into())
            }
        }
    }
}

fn missing_message(env: &Env) -> String {
    match &env.explicit {
        Some(explicit) => format!(
            "LANTERN_ADB={} is not an executable file",
            explicit_path(explicit).display()
        ),
        None => {
            let searched: Vec<String> = candidates(env)
                .iter()
                .map(|(path, _)| path.display().to_string())
                .collect();
            format!(
                "adb not found; Lantern can't see phones. Install adb or set \
                 LANTERN_ADB=/path/to/adb (searched: {})",
                searched.join(", ")
            )
        }
    }
}

/// Process-wide `Locator` with `Env::from_process()`.
pub fn program() -> OsString {
    static LOCATOR: OnceLock<Locator> = OnceLock::new();
    LOCATOR
        .get_or_init(Locator::new)
        .program_with(&Env::from_process())
}

#[cfg(test)]
#[path = "adb_locate_tests.rs"]
mod tests;
