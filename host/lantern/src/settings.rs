//! `~/.config/lantern/settings.toml`: Lantern's user settings.
//!
//! The tray menu writes the file through [`set`] (a click flips through
//! [`SettingsHandle::toggle`]); hand edits are picked up by
//! [`SettingsHandle::spawn_poll`] within [`POLL`]. Readers hold a `watch` of the typed values.
//! - A missing file or key means the default (every setting on except `autoconnect` and
//!   `screen_off`; `notifications`, `app_sound`, `pc_microphone` and `echo_cancel` are on).
//! - A known key with a wrong-typed value gets its default plus a warning; unknown keys are
//!   ignored when reading and kept when writing.
//! - A file that doesn't parse gives the defaults and is never overwritten: [`set`] refuses.
//! - Writing regenerates [`HEADER`] and drops any other comments.

use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use anyhow::{anyhow, bail, Context, Result};
use tokio::sync::watch;
use toml::{Table, Value};

/// The comment at the top of every file Lantern writes.
pub const HEADER: &str = "\
# Lantern settings. Lantern's tray menu changes this file; edits here apply within a few seconds.
# clipboard_sync: copy text between the PC and the phone (true/false).
# lantern_keyboard: type on the phone through the Lantern keyboard (true/false; applies at the next connection).
# autoconnect: connect a phone as soon as it is plugged in (true/false; when false, Lantern asks each time).
# screen_off: turn the phone's own screen off while it is connected (true/false; applies at the next connection).
# notifications: show a connected phone's notifications here (true/false; off closes them at once; the phone stops sending them at the next connection).
# app_sound: play window apps' sound on this PC (true/false; applies to windows opened afterwards).
# pc_microphone: use this PC's microphone in window apps (true/false; on applies to windows opened afterwards, off stops every PC microphone at once).
# echo_cancel: remove echo from the PC microphone (true/false; applies the next time a microphone opens).
";

/// How often [`SettingsHandle::spawn_poll`] checks the file for hand edits.
pub const POLL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Copy text between the PC and the phone; applies at once.
    pub clipboard_sync: bool,
    /// Type through the Lantern keyboard; applies at the next connection.
    pub lantern_keyboard: bool,
    /// Connect a phone as soon as it is plugged in (else Lantern asks); read at each plug-in.
    pub autoconnect: bool,
    /// Turn the phone's own screen off while it is connected; applies at the next connection.
    pub screen_off: bool,
    /// Show a connected phone's notifications; off closes them at once, and the phone stops
    /// sending them (and Lantern takes its notification access back) at the next connection.
    pub notifications: bool,
    /// Play window apps' sound on this PC; applies to windows opened afterwards.
    pub app_sound: bool,
    /// Use this PC's microphone in window apps; on applies to windows opened afterwards, off
    /// stops every PC microphone at once (and none starts again for the windows open then).
    pub pc_microphone: bool,
    /// Remove echo from the PC microphone; applies the next time a microphone opens.
    pub echo_cancel: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            clipboard_sync: true,
            lantern_keyboard: true,
            autoconnect: false,
            screen_off: false,
            notifications: true,
            app_sound: true,
            pc_microphone: true,
            echo_cancel: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    ClipboardSync,
    LanternKeyboard,
    Autoconnect,
    ScreenOff,
    Notifications,
    AppSound,
    PcMicrophone,
    EchoCancel,
}

impl Key {
    const ALL: [Key; 8] = [
        Key::ClipboardSync,
        Key::LanternKeyboard,
        Key::Autoconnect,
        Key::ScreenOff,
        Key::Notifications,
        Key::AppSound,
        Key::PcMicrophone,
        Key::EchoCancel,
    ];

    /// The key's name in the file.
    pub fn name(self) -> &'static str {
        match self {
            Key::ClipboardSync => "clipboard_sync",
            Key::LanternKeyboard => "lantern_keyboard",
            Key::Autoconnect => "autoconnect",
            Key::ScreenOff => "screen_off",
            Key::Notifications => "notifications",
            Key::AppSound => "app_sound",
            Key::PcMicrophone => "pc_microphone",
            Key::EchoCancel => "echo_cancel",
        }
    }

    fn field(self, settings: &mut Settings) -> &mut bool {
        match self {
            Key::ClipboardSync => &mut settings.clipboard_sync,
            Key::LanternKeyboard => &mut settings.lantern_keyboard,
            Key::Autoconnect => &mut settings.autoconnect,
            Key::ScreenOff => &mut settings.screen_off,
            Key::Notifications => &mut settings.notifications,
            Key::AppSound => &mut settings.app_sound,
            Key::PcMicrophone => &mut settings.pc_microphone,
            Key::EchoCancel => &mut settings.echo_cancel,
        }
    }

    /// This key's value in `settings`.
    pub fn get(self, settings: &Settings) -> bool {
        match self {
            Key::ClipboardSync => settings.clipboard_sync,
            Key::LanternKeyboard => settings.lantern_keyboard,
            Key::Autoconnect => settings.autoconnect,
            Key::ScreenOff => settings.screen_off,
            Key::Notifications => settings.notifications,
            Key::AppSound => settings.app_sound,
            Key::PcMicrophone => settings.pc_microphone,
            Key::EchoCancel => settings.echo_cancel,
        }
    }
}

/// `$XDG_CONFIG_HOME/lantern/settings.toml`, else `~/.config/lantern/settings.toml`.
pub fn default_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("lantern").join("settings.toml"))
}

/// The file's table, or its syntax error as `line N: <message>`.
fn parse_table(text: &str) -> Result<Table, String> {
    text.parse::<Table>().map_err(|error| {
        let message = error.message().trim();
        match error.span() {
            Some(span) => {
                let line = text[..span.start.min(text.len())].matches('\n').count() + 1;
                format!("line {line}: {message}")
            }
            None => message.to_owned(),
        }
    })
}

/// The settings a table gives, plus one warning per known key with a wrong-typed value.
fn from_table(table: &Table) -> (Settings, Vec<String>) {
    let mut settings = Settings::default();
    let mut warnings = Vec::new();
    for key in Key::ALL {
        let field = key.field(&mut settings);
        match table.get(key.name()) {
            None => {}
            Some(Value::Boolean(value)) => *field = *value,
            Some(_) => warnings.push(format!(
                "{} must be true or false; using {}",
                key.name(),
                *field
            )),
        }
    }
    (settings, warnings)
}

/// Parses a file's text. `Err` is a TOML syntax error (with its line); the `Vec` holds
/// per-key warnings.
pub fn parse(text: &str) -> Result<(Settings, Vec<String>), String> {
    parse_table(text).map(|table| from_table(&table))
}

/// Reads `path`: an absent file gives the defaults; one that can't be read or parsed gives
/// the defaults plus the error text. Logs its error or warnings; callers load once per file
/// change, so nothing repeats while the file stays the same.
pub fn load(path: &Path) -> (Settings, Option<String>) {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return (Settings::default(), None),
        Err(error) => {
            let error = format!("cannot read {}: {error}", path.display());
            tracing::warn!(error, "settings file unreadable; using the defaults");
            return (Settings::default(), Some(error));
        }
    };
    match parse(&text) {
        Ok((settings, warnings)) => {
            for warning in warnings {
                tracing::warn!(path = %path.display(), "{warning}");
            }
            (settings, None)
        }
        Err(error) => {
            tracing::warn!(path = %path.display(), error, "settings.toml has an error; using the defaults");
            (Settings::default(), Some(error))
        }
    }
}

/// Sets `key` in the file at `path`, keeping every other key (comments other than [`HEADER`]
/// are dropped). An absent file starts empty; one that doesn't parse is left as it is.
pub fn set(path: &Path, key: Key, value: bool) -> Result<Settings> {
    update(path, key, |_| value)
}

/// [`set`] with the new value computed from the one the file holds now (its default when
/// absent or wrong-typed).
fn update(path: &Path, key: Key, f: impl FnOnce(bool) -> bool) -> Result<Settings> {
    let mut table = match std::fs::read_to_string(path) {
        Ok(text) => parse_table(&text)
            .map_err(|error| anyhow!("settings.toml has an error: {error}; fix it first"))?,
        Err(error) if error.kind() == ErrorKind::NotFound => Table::new(),
        Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
    };
    let current = key.get(&from_table(&table).0);
    table.insert(key.name().to_owned(), Value::Boolean(f(current)));
    write(path, &table)?;
    Ok(from_table(&table).0)
}

/// Writes [`HEADER`] and the defaults to `path` if nothing is there.
pub fn ensure_file(path: &Path) -> Result<()> {
    if std::fs::symlink_metadata(path).is_ok() {
        return Ok(());
    }
    let mut defaults = Settings::default();
    let mut table = Table::new();
    for key in Key::ALL {
        let value = *key.field(&mut defaults);
        table.insert(key.name().to_owned(), Value::Boolean(value));
    }
    write(path, &table)
}

/// [`HEADER`] + `table`, atomically: a 0600 temp file renamed over `path`, in a directory
/// created 0700 if missing.
fn write(path: &Path, table: &Table) -> Result<()> {
    let dir = path
        .parent()
        .with_context(|| format!("{} has no directory", path.display()))?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("create {}", dir.display()))?;
    let name = path
        .file_name()
        .with_context(|| format!("{} has no file name", path.display()))?;
    let tmp = dir.join(format!(
        ".{}.tmp-{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .with_context(|| format!("create {}", tmp.display()))?;
        file.write_all(format!("{HEADER}{table}").as_bytes())
            .and_then(|()| file.sync_all())
            .with_context(|| format!("write {}", tmp.display()))?;
        std::fs::rename(&tmp, path)
            .with_context(|| format!("rename {} to {}", tmp.display(), path.display()))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// What [`SettingsHandle::spawn_poll`] compares: the file's mtime and length (`None` if absent
/// or unreadable).
fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The settings file plus a `watch` of its values, shared by everything in lanternd.
#[derive(Clone)]
pub struct SettingsHandle {
    path: Option<PathBuf>,
    tx: watch::Sender<Settings>,
    /// The file's read or parse error while it has one ([`load`]).
    error: watch::Sender<Option<String>>,
    /// The file's stamp when [`Self::new`] loaded it.
    loaded: Option<(SystemTime, u64)>,
    /// Held across [`Self::set`] and [`Self::toggle`]: concurrent writes would share one temp
    /// file name, and a flip must read and write in one step.
    writing: Arc<Mutex<()>>,
    /// [`Self::fixed`]: no file; [`Self::set`] only publishes.
    fixed: bool,
    /// How many times `pc_microphone` went from on to off, counted before the new value is
    /// published: a reader that sees an off→on pair coalesced into "on" still sees the off.
    mic_offs: Arc<AtomicU64>,
}

#[cfg(test)]
thread_local! {
    /// Test seam (R6): runs once, on this thread, right before `write_key` publishes a file
    /// write, so a test can land a foreign publish (as the file poll's) exactly there.
    static BEFORE_PUBLISH: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Counts an on→off edge of `pc_microphone` from `old` to `new` in `mic_offs`.
fn count_mic_off(mic_offs: &AtomicU64, old: &Settings, new: &Settings) {
    if old.pc_microphone && !new.pc_microphone {
        mic_offs.fetch_add(1, Ordering::SeqCst);
    }
}

impl SettingsHandle {
    /// Loads `path` once. With `None` (no config directory) the defaults hold and writes are
    /// refused.
    pub fn new(path: Option<PathBuf>) -> Self {
        let loaded = path.as_deref().and_then(stamp);
        let (settings, error) = path.as_deref().map(load).unwrap_or_default();
        Self {
            path,
            tx: watch::Sender::new(settings),
            error: watch::Sender::new(error),
            loaded,
            writing: Arc::default(),
            fixed: false,
            mic_offs: Arc::default(),
        }
    }

    /// For tests: `settings` with no file behind them. [`Self::set`] updates the watch only.
    pub fn fixed(settings: Settings) -> Self {
        Self {
            path: None,
            tx: watch::Sender::new(settings),
            error: watch::Sender::new(None),
            loaded: None,
            writing: Arc::default(),
            fixed: true,
            mic_offs: Arc::default(),
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<Settings> {
        self.tx.subscribe()
    }

    pub fn get(&self) -> Settings {
        self.tx.borrow().clone()
    }

    /// The file's read or parse error, while the defaults stand in for it.
    pub fn error(&self) -> Option<String> {
        self.error.borrow().clone()
    }

    /// Woken whenever [`Self::error`] changes.
    pub fn subscribe_error(&self) -> watch::Receiver<Option<String>> {
        self.error.subscribe()
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The count of `pc_microphone` on→off edges, bumped before each such value is published
    /// (shared by every clone). Never blocks.
    pub fn mic_offs(&self) -> Arc<AtomicU64> {
        self.mic_offs.clone()
    }

    /// Writes `key` to the file ([`set`]) and publishes the result at once. Blocks on file IO
    /// (and on another thread's `set`).
    pub fn set(&self, key: Key, value: bool) -> Result<()> {
        self.write_key(key, |_| value).map(|_| ())
    }

    /// Flips `key` in one read-modify-write under the handle's lock, so two quick clicks can't
    /// both read the same value and lose a flip. The value flipped is the file's (a hand edit
    /// the poll hasn't seen yet counts). Returns the new value, which is published at once.
    pub fn toggle(&self, key: Key) -> Result<bool> {
        self.write_key(key, |current| !current)
    }

    /// Sets `key` to `f(its current value)` under [`Self::writing`] and publishes the result.
    fn write_key(&self, key: Key, f: impl FnOnce(bool) -> bool) -> Result<bool> {
        let _writing = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        if self.fixed {
            let mut value = false;
            let mic_offs = &self.mic_offs;
            self.tx.send_modify(|settings| {
                let old = settings.clone();
                let field = key.field(settings);
                *field = f(*field);
                value = *field;
                count_mic_off(mic_offs, &old, settings);
            });
            return Ok(value);
        }
        let Some(path) = &self.path else {
            bail!("no settings file (no config directory)");
        };
        let settings = update(path, key, f)?;
        let value = key.get(&settings);
        tracing::info!(key = key.name(), value, "setting changed");
        #[cfg(test)]
        if let Some(hook) = BEFORE_PUBLISH.with(|h| h.borrow_mut().take()) {
            hook();
        }
        // Counted inside the publish, against the value replaced (R6: a poll publish can't land
        // between a separate read and the replace).
        self.tx.send_modify(|current| {
            count_mic_off(&self.mic_offs, current, &settings);
            *current = settings;
        });
        // The file parsed, so any earlier error is gone.
        self.error.send_if_modified(|error| error.take().is_some());
        Ok(value)
    }

    /// Reloads the file whenever its mtime or length changes, checking every [`POLL`].
    /// Subscribers are woken only when a value (or the error) actually changed.
    pub fn spawn_poll(&self) -> tokio::task::JoinHandle<()> {
        let (path, tx, errors, mut last, mic_offs) = (
            self.path.clone(),
            self.tx.clone(),
            self.error.clone(),
            self.loaded,
            self.mic_offs.clone(),
        );
        tokio::spawn(async move {
            let Some(path) = path else {
                return;
            };
            let mut tick = tokio::time::interval(POLL);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            tick.tick().await; // the first tick is immediate
            loop {
                tick.tick().await;
                let now = stamp(&path);
                if now == last {
                    continue;
                }
                last = now;
                let (settings, error) = load(&path);
                tx.send_if_modified(|current| {
                    if *current == settings {
                        return false;
                    }
                    tracing::info!(?settings, "settings file changed");
                    count_mic_off(&mic_offs, current, &settings);
                    *current = settings;
                    true
                });
                // After the values, so an error watcher sees the values it came with.
                errors.send_if_modified(|current| {
                    let changed = *current != error;
                    *current = error;
                    changed
                });
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static DIRS: AtomicUsize = AtomicUsize::new(0);

    /// A fresh scratch directory (not created) for one test.
    fn scratch() -> PathBuf {
        let n = DIRS.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("lantern-settings-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn defaults_when_absent() {
        let path = scratch().join("lantern").join("settings.toml");
        assert_eq!(load(&path), (Settings::default(), None));
        assert_eq!(
            Settings::default(),
            Settings {
                clipboard_sync: true,
                lantern_keyboard: true,
                autoconnect: false,
                screen_off: false,
                notifications: true,
                app_sound: true,
                pc_microphone: true,
                echo_cancel: true,
            }
        );
        let handle = SettingsHandle::new(Some(path.clone()));
        assert_eq!(handle.get(), Settings::default());
        assert_eq!(handle.path(), Some(path.as_path()));
        assert!(!path.exists(), "loading must not create the file");
        // No path at all: defaults, and writes are refused.
        let none = SettingsHandle::new(None);
        assert_eq!(none.get(), Settings::default());
        assert!(none.set(Key::ClipboardSync, false).is_err());
        assert_eq!(Key::ClipboardSync.name(), "clipboard_sync");
        assert_eq!(Key::LanternKeyboard.name(), "lantern_keyboard");
        assert_eq!(Key::Autoconnect.name(), "autoconnect");
        assert_eq!(Key::ScreenOff.name(), "screen_off");
    }

    #[test]
    fn screen_off_defaults_off() {
        assert!(!Settings::default().screen_off);
        assert!(!parse("clipboard_sync = false\n").unwrap().0.screen_off);
        assert!(parse("screen_off = true\n").unwrap().0.screen_off);
        assert!(HEADER.contains("# screen_off: turn the phone's own screen off"));
        let path = scratch().join("lantern").join("settings.toml");
        ensure_file(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("screen_off = false"), "{text}");
        assert!(set(&path, Key::ScreenOff, true).unwrap().screen_off);
        assert!(load(&path).0.screen_off);
    }

    #[test]
    fn autoconnect_defaults_off() {
        assert!(!Settings::default().autoconnect);
        assert!(!parse("clipboard_sync = false\n").unwrap().0.autoconnect);
        // The header explains it; a fresh file writes it out as false.
        assert!(HEADER.contains(
            "# autoconnect: connect a phone as soon as it is plugged in \
             (true/false; when false, Lantern asks each time).\n"
        ));
        let path = scratch().join("lantern").join("settings.toml");
        ensure_file(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("autoconnect = false"), "{text}");
    }

    #[test]
    fn parses_autoconnect() {
        let (s, warnings) = parse("autoconnect = true\n").unwrap();
        assert!(s.autoconnect);
        assert!(s.clipboard_sync && s.lantern_keyboard);
        assert!(warnings.is_empty());
        let (s, warnings) = parse("autoconnect = 1\n").unwrap();
        assert!(!s.autoconnect);
        assert_eq!(
            warnings,
            vec!["autoconnect must be true or false; using false".to_owned()]
        );
        let dir = scratch();
        let path = dir.join("settings.toml");
        assert!(set(&path, Key::Autoconnect, true).unwrap().autoconnect);
        assert!(load(&path).0.autoconnect);
    }

    #[test]
    fn fixed_handle_sets_without_a_file() {
        let handle = SettingsHandle::fixed(Settings::default());
        let mut rx = handle.subscribe();
        handle.set(Key::Autoconnect, true).unwrap();
        assert!(rx.has_changed().unwrap());
        assert!(rx.borrow_and_update().autoconnect);
        assert_eq!(handle.path(), None);
        assert!(Key::Autoconnect.get(&handle.get()));
    }

    #[test]
    fn parses_both_keys() {
        let (s, warnings) =
            parse("clipboard_sync = false\nlantern_keyboard = false\nfuture = 3\n").unwrap();
        assert_eq!(
            s,
            Settings {
                clipboard_sync: false,
                lantern_keyboard: false,
                autoconnect: false,
                screen_off: false,
                notifications: true,
                app_sound: true,
                pc_microphone: true,
                echo_cancel: true,
            }
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let (s, _) = parse("lantern_keyboard = false\n").unwrap();
        assert_eq!(
            s,
            Settings {
                clipboard_sync: true,
                lantern_keyboard: false,
                autoconnect: false,
                screen_off: false,
                notifications: true,
                app_sound: true,
                pc_microphone: true,
                echo_cancel: true,
            }
        );
        assert_eq!(parse("").unwrap(), (Settings::default(), vec![]));
    }

    #[test]
    fn bad_value_type_uses_default() {
        let (s, warnings) = parse("clipboard_sync = \"no\"\nlantern_keyboard = false\n").unwrap();
        assert!(s.clipboard_sync);
        assert!(!s.lantern_keyboard);
        assert_eq!(
            warnings,
            vec!["clipboard_sync must be true or false; using true".to_owned()]
        );
    }

    #[test]
    fn bad_screen_off_type_uses_default() {
        let (s, warnings) = parse("screen_off = 1\nlantern_keyboard = false\n").unwrap();
        assert_eq!(
            s,
            Settings {
                lantern_keyboard: false,
                ..Settings::default()
            }
        );
        assert!(
            !s.screen_off,
            "a wrong-typed screen_off leaves the screen on"
        );
        assert_eq!(
            warnings,
            vec!["screen_off must be true or false; using false".to_owned()]
        );
    }

    #[test]
    fn unparseable_file_is_not_overwritten() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        let bytes = b"clipboard_sync = \n";
        std::fs::write(&path, bytes).unwrap();
        let (s, err) = load(&path);
        assert_eq!(s, Settings::default());
        let err = err.expect("an unparseable file is an error");
        assert!(err.contains("line 1"), "{err}");
        let refused = set(&path, Key::ClipboardSync, false).unwrap_err();
        let msg = format!("{refused:#}");
        assert!(
            msg.starts_with("settings.toml has an error: ") && msg.ends_with("; fix it first"),
            "{msg}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(ensure_file(&path).is_ok());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    /// `SettingsHandle::toggle` on a file that doesn't parse refuses like `set`: the file is
    /// not overwritten and the published value does not move.
    #[test]
    fn toggle_refuses_an_unparseable_file() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        let bytes = b"notifications = \n";
        std::fs::write(&path, bytes).unwrap();
        let handle = SettingsHandle::new(Some(path.clone()));
        let before = handle.get();
        let refused = handle.toggle(Key::Notifications).unwrap_err();
        let msg = format!("{refused:#}");
        assert!(
            msg.starts_with("settings.toml has an error: ") && msg.ends_with("; fix it first"),
            "{msg}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(handle.get(), before);
    }

    #[test]
    fn set_keeps_unknown_keys() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        std::fs::write(&path, "# my note\nfuture = 3\nlantern_keyboard = false\n").unwrap();
        let s = set(&path, Key::ClipboardSync, false).unwrap();
        assert_eq!(
            s,
            Settings {
                clipboard_sync: false,
                lantern_keyboard: false,
                autoconnect: false,
                screen_off: false,
                notifications: true,
                app_sound: true,
                pc_microphone: true,
                echo_cancel: true,
            }
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(HEADER), "{text}");
        let table = text.parse::<Table>().unwrap();
        assert_eq!(table.get("future"), Some(&Value::Integer(3)));
        assert_eq!(table.get("clipboard_sync"), Some(&Value::Boolean(false)));
        assert_eq!(table.get("lantern_keyboard"), Some(&Value::Boolean(false)));
        assert_eq!(load(&path), (s, None));
    }

    #[test]
    fn set_creates_dir_and_file_0600() {
        let root = scratch();
        let path = root.join("lantern").join("settings.toml");
        let handle = SettingsHandle::new(Some(path.clone()));
        let mut rx = handle.subscribe();
        handle.set(Key::LanternKeyboard, false).unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert!(rx.has_changed().unwrap());
        assert!(!rx.borrow_and_update().lantern_keyboard);
        assert!(!handle.get().lantern_keyboard);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(HEADER), "{text}");
        // No temp file is left next to it.
        let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("settings.toml")]);
    }

    #[test]
    fn ensure_file_writes_header_and_defaults_once() {
        let path = scratch().join("lantern").join("settings.toml");
        ensure_file(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(HEADER), "{text}");
        assert_eq!(parse(&text).unwrap(), (Settings::default(), vec![]));
        assert!(text.contains("clipboard_sync = true"), "{text}");
        assert!(text.contains("lantern_keyboard = true"), "{text}");
        assert_eq!(mode(&path), 0o600);
        set(&path, Key::ClipboardSync, false).unwrap();
        ensure_file(&path).unwrap();
        assert!(
            !load(&path).0.clipboard_sync,
            "ensure_file rewrote an existing file"
        );
    }

    #[tokio::test]
    async fn poll_picks_up_hand_edit() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        std::fs::write(&path, "clipboard_sync = true\n").unwrap();
        let handle = SettingsHandle::new(Some(path.clone()));
        let mut rx = handle.subscribe();
        let poll = handle.spawn_poll();
        // A different length, so the change is seen even with a coarse mtime.
        std::fs::write(&path, "clipboard_sync = false\n").unwrap();
        tokio::time::timeout(Duration::from_secs(3), rx.changed())
            .await
            .expect("the hand edit was not picked up within 3 s")
            .unwrap();
        assert!(!rx.borrow().clipboard_sync);
        assert!(!handle.get().clipboard_sync);
        poll.abort();
    }

    #[tokio::test]
    async fn error_is_published_and_cleared() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        std::fs::write(&path, "clipboard_sync = \n").unwrap();
        let handle = SettingsHandle::new(Some(path.clone()));
        assert!(handle.error().unwrap().contains("line 1"));
        let mut errors = handle.subscribe_error();
        assert!(errors.borrow_and_update().is_some());
        // The tray's set is refused and the error stays.
        assert!(handle.set(Key::ClipboardSync, false).is_err());
        assert!(handle.error().is_some());
        let poll = handle.spawn_poll();
        std::fs::write(&path, "clipboard_sync = false\n").unwrap();
        tokio::time::timeout(Duration::from_secs(3), errors.changed())
            .await
            .expect("the fixed file was not picked up within 3 s")
            .unwrap();
        assert_eq!(*errors.borrow(), None);
        assert_eq!(handle.error(), None);
        assert!(!handle.get().clipboard_sync);
        // Broken again by hand: the error comes back.
        std::fs::write(&path, "clipboard_sync = = =\n").unwrap();
        tokio::time::timeout(Duration::from_secs(3), errors.changed())
            .await
            .expect("the broken file was not picked up within 3 s")
            .unwrap();
        assert!(handle.error().is_some());
        poll.abort();
    }

    #[test]
    fn notifications_defaults_on_and_roundtrips() {
        assert!(Settings::default().notifications);
        assert_eq!(Key::Notifications.name(), "notifications");
        assert_eq!(Key::ALL.len(), 8);
        assert!(parse("clipboard_sync = false\n").unwrap().0.notifications);
        assert!(HEADER.contains(
            "# notifications: show a connected phone's notifications here (true/false; off \
             closes them at once; the phone stops sending them at the next connection).\n"
        ));
        let dir = scratch();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        std::fs::write(&path, "future = 3\n").unwrap();
        assert!(load(&path).0.notifications, "a missing key is on");
        assert!(!set(&path, Key::Notifications, false).unwrap().notifications);
        assert!(!load(&path).0.notifications);
        let table = std::fs::read_to_string(&path)
            .unwrap()
            .parse::<Table>()
            .unwrap();
        assert_eq!(table.get("notifications"), Some(&Value::Boolean(false)));
        assert_eq!(
            table.get("future"),
            Some(&Value::Integer(3)),
            "unknown keys kept"
        );
        let (s, warnings) = parse("notifications = 1\n").unwrap();
        assert!(s.notifications);
        assert_eq!(
            warnings,
            vec!["notifications must be true or false; using true".to_owned()]
        );
        let fresh = scratch().join("lantern").join("settings.toml");
        ensure_file(&fresh).unwrap();
        let text = std::fs::read_to_string(&fresh).unwrap();
        assert!(text.contains("notifications = true"), "{text}");
    }

    /// The folded race fix: a flip is one read-modify-write under the handle's lock, so two
    /// quick clicks (here 2 x 50) never lose one.
    #[test]
    fn toggle_flips_under_the_lock() {
        let path = scratch().join("lantern").join("settings.toml");
        let handle = SettingsHandle::new(Some(path.clone()));
        let original = handle.get().notifications;
        let threads: Vec<_> = (0..2)
            .map(|_| {
                let handle = handle.clone();
                std::thread::spawn(move || {
                    for _ in 0..50 {
                        handle.toggle(Key::Notifications).unwrap();
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(load(&path).0.notifications, original, "a flip was lost");
        assert_eq!(handle.get().notifications, original);
        // Each toggle returns the value now in the file (and published).
        for expected in [!original, original, !original] {
            let now = handle.toggle(Key::Notifications).unwrap();
            assert_eq!(now, expected);
            assert_eq!(load(&path).0.notifications, now);
            assert_eq!(handle.get().notifications, now);
        }
        // It flips what the file holds, even before the poll saw a hand edit.
        std::fs::write(&path, "screen_off = true\n").unwrap();
        assert!(!handle.toggle(Key::ScreenOff).unwrap());
        assert!(!load(&path).0.screen_off);
        // A fixed handle flips its watch.
        let fixed = SettingsHandle::fixed(Settings::default());
        assert!(!fixed.toggle(Key::Notifications).unwrap());
        assert!(!fixed.get().notifications);
        assert!(SettingsHandle::new(None)
            .toggle(Key::Notifications)
            .is_err());
    }

    #[test]
    fn concurrent_sets_all_land() {
        let path = scratch().join("lantern").join("settings.toml");
        let handle = SettingsHandle::new(Some(path.clone()));
        let threads: Vec<_> = (0..8)
            .map(|n| {
                let handle = handle.clone();
                std::thread::spawn(move || {
                    for _ in 0..20 {
                        let key = if n % 2 == 0 {
                            Key::ClipboardSync
                        } else {
                            Key::LanternKeyboard
                        };
                        handle.set(key, n % 4 < 2).unwrap();
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert!(load(&path).1.is_none());
    }

    #[test]
    fn audio_keys_default_true() {
        let d = Settings::default();
        assert!(d.app_sound && d.pc_microphone && d.echo_cancel);
        assert_eq!(Key::AppSound.name(), "app_sound");
        assert_eq!(Key::PcMicrophone.name(), "pc_microphone");
        assert_eq!(Key::EchoCancel.name(), "echo_cancel");
        let (s, warnings) = parse("clipboard_sync = false\n").unwrap();
        assert!(s.app_sound && s.pc_microphone && s.echo_cancel, "{s:?}");
        assert!(warnings.is_empty());
        // A wrong type: the default (on) plus a warning.
        let (s, warnings) = parse("pc_microphone = 0\n").unwrap();
        assert!(s.pc_microphone);
        assert_eq!(
            warnings,
            vec!["pc_microphone must be true or false; using true".to_owned()]
        );
        // A fresh file holds all three, on.
        let path = scratch().join("lantern").join("settings.toml");
        ensure_file(&path).unwrap();
        let table = std::fs::read_to_string(&path)
            .unwrap()
            .parse::<Table>()
            .unwrap();
        for key in ["app_sound", "pc_microphone", "echo_cancel"] {
            assert_eq!(table.get(key), Some(&Value::Boolean(true)), "{key}");
        }
    }

    #[test]
    fn audio_keys_roundtrip() {
        for key in [Key::AppSound, Key::PcMicrophone, Key::EchoCancel] {
            let path = scratch().join("lantern").join("settings.toml");
            let s = set(&path, key, false).unwrap();
            assert!(!key.get(&s), "{}", key.name());
            let (loaded, error) = load(&path);
            assert_eq!(error, None);
            assert_eq!(loaded, s);
            assert!(!key.get(&loaded), "{}", key.name());
            // Only that key moved.
            for other in Key::ALL {
                if other != key {
                    assert_eq!(
                        other.get(&loaded),
                        other.get(&Settings::default()),
                        "{} changed {}",
                        key.name(),
                        other.name()
                    );
                }
            }
            let handle = SettingsHandle::new(Some(path.clone()));
            assert!(handle.toggle(key).unwrap(), "{}", key.name());
            assert!(key.get(&handle.get()));
            assert!(key.get(&load(&path).0));
        }
    }

    #[test]
    fn header_mentions_audio_keys() {
        for line in [
            "# app_sound: play window apps' sound on this PC (true/false; applies to windows opened afterwards).\n",
            "# pc_microphone: use this PC's microphone in window apps (true/false; on applies to windows opened afterwards, off stops every PC microphone at once).\n",
            "# echo_cancel: remove echo from the PC microphone (true/false; applies the next time a microphone opens).\n",
        ] {
            assert!(HEADER.contains(line), "{line}");
        }
    }

    /// G1 (fix round 1): every on→off edge of `pc_microphone` is counted before it is
    /// published, whichever way it comes (set, toggle, the fixed handle).
    #[test]
    fn mic_offs_count_each_off_edge() {
        let path = scratch().join("lantern").join("settings.toml");
        let handle = SettingsHandle::new(Some(path));
        let offs = handle.mic_offs();
        handle.set(Key::PcMicrophone, false).unwrap();
        handle.set(Key::PcMicrophone, false).unwrap();
        assert_eq!(offs.load(Ordering::SeqCst), 1, "off→off is no edge");
        handle.set(Key::PcMicrophone, true).unwrap();
        assert!(!handle.toggle(Key::PcMicrophone).unwrap());
        assert_eq!(offs.load(Ordering::SeqCst), 2);
        handle.set(Key::AppSound, false).unwrap();
        assert_eq!(offs.load(Ordering::SeqCst), 2, "another key is no edge");
        let fixed = SettingsHandle::fixed(Settings::default());
        fixed.set(Key::PcMicrophone, false).unwrap();
        assert_eq!(fixed.mic_offs().load(Ordering::SeqCst), 1);
    }

    /// R6 (Task 5 re-review A-N1): a file write counts its `pc_microphone` off edge inside the
    /// publish (`send_modify`, against the value it replaces), as the poll and fixed paths do.
    /// A separate `borrow()` then `send_replace` lets a poll publish land between the two and
    /// leaves a published on→off uncounted. That window is a few instructions wide, so no
    /// stress test hits it reliably: the body of `write_key` is checked instead, and the count
    /// on the file path once more by behaviour.
    #[test]
    fn write_key_counts_the_off_edge_inside_the_publish() {
        let src = include_str!("settings.rs");
        let start = src.find("    fn write_key(").expect("write_key");
        let len = src[start..].find("\n    }\n").expect("write_key's end");
        let body = &src[start..start + len];
        assert!(
            !body.contains("send_replace"),
            "write_key publishes in two steps"
        );
        assert!(
            !body.contains(".borrow()") && !body.contains("self.get()"),
            "write_key reads the watch outside the publish"
        );
        assert!(
            body.contains("count_mic_off(&self.mic_offs, current, &settings)"),
            "the file path's off edge is not counted against the value it replaces"
        );
        let file_path = &body[body.find("update(path").expect("the file path")..];
        let publish = file_path
            .find("send_modify")
            .expect("a send_modify on the file path");
        assert!(
            file_path[publish..].contains("count_mic_off"),
            "the off edge is not counted inside the publish"
        );
    }

    /// B4: R6 by behaviour, through the seam right before the file write's publish.
    #[test]
    fn a_poll_publish_right_before_a_write_is_counted() {
        // A poll publish of `on` lands right before the write's own
        // publish of `off` (the test seam): that on→off is published, so it must be counted.
        // With a compare before that point and a replace after it, the count missed it.
        let path = scratch().join("lantern").join("settings.toml");
        let handle = SettingsHandle::new(Some(path));
        let offs = handle.mic_offs();
        handle.set(Key::PcMicrophone, false).unwrap();
        assert_eq!(offs.load(Ordering::SeqCst), 1);
        let tx = handle.tx.clone();
        BEFORE_PUBLISH.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || tx.send_modify(|s| s.pc_microphone = true)))
        });
        handle.set(Key::PcMicrophone, false).unwrap();
        assert!(
            BEFORE_PUBLISH.with(|h| h.borrow().is_none()),
            "the seam ran"
        );
        assert_eq!(
            offs.load(Ordering::SeqCst),
            2,
            "a published on→off went uncounted"
        );
        assert!(!handle.get().pc_microphone);
    }
}
