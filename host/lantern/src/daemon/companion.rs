//! Keeps the companion app (`dev.lantern.companion`: keyboard and app list) installed on the
//! phone at exactly the build embedded in `lantern`, and tells the user the first time Lantern
//! installs something on a phone.
//!
//! It also grants and revokes the companion's notification access ([`LISTENER`]) to follow the
//! `notifications` setting. Access changes go only through `cmd notification
//! allow_listener|disallow_listener` (the `enabled_notification_listeners` setting is only
//! read), are recorded in the device record (`notif_access`) before the phone is changed, and
//! never fail or hold up a session past [`ACCESS_LIMIT`]. Each connection reads the phone's
//! list once and the setting decides ([`access_step`]); the record never decides whether a
//! grant is tried, so no crash, timeout or reinstall can leave the access stuck off. A grant
//! keeps `notif_access` true only once the list was read back holding the listener; on every
//! other way out (including the session start being dropped part-way) the record goes back to
//! false, so a grant that lands late is adopted, with its one-time notice, at the next
//! connection.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};

use crate::adb::{Adb, ShellOutput, ADB_CALL_TIMEOUT, ADB_INSTALL_TIMEOUT};
use crate::daemon::session::hex;

pub static COMPANION_APK: &[u8] = include_bytes!("../../assets/companion.apk");

/// The companion's package name.
pub const PACKAGE: &str = "dev.lantern.companion";

/// What [`ensure`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Install {
    /// The installed APK already is the embedded one.
    Current,
    /// The companion was not installed; now it is.
    Installed,
    /// Another build was installed; it was replaced.
    Updated,
}

/// The embedded companion APK's SHA-256 (lowercase hex).
pub fn companion_sha() -> String {
    hex(&Sha256::digest(COMPANION_APK))
}

/// The installed APK path from `pm path` output (`package:<path>` per split; the base APK is
/// preferred), or `None` if there is none.
pub fn parse_pm_path(output: &str) -> Option<String> {
    let paths: Vec<&str> = output
        .lines()
        .filter_map(|line| line.trim().strip_prefix("package:"))
        .filter(|path| !path.is_empty())
        .collect();
    paths
        .iter()
        .find(|path| path.ends_with("/base.apk"))
        .or(paths.first())
        .map(|path| (*path).to_owned())
}

/// The companion's installed APK path for user 0, or `None` when it is not installed. A failure
/// that is not "not installed" (`pm path` exits 1 with no output) is an error.
pub async fn installed_path(adb: &Adb) -> Result<Option<String>> {
    let out = adb
        .shell_output(&["pm", "path", "--user", "0", PACKAGE], ADB_CALL_TIMEOUT)
        .await
        .context("pm path")?;
    match parse_pm_path(&out.text) {
        Some(path) => Ok(Some(path)),
        None if out.text.trim().is_empty() => Ok(None),
        None => bail!("pm path {PACKAGE}: {}", out.text.trim()),
    }
}

fn install_ok(out: &ShellOutput) -> bool {
    out.success && out.text.lines().any(|line| line.trim() == "Success")
}

async fn pm_install(adb: &Adb, remote: &str) -> Result<ShellOutput> {
    adb.shell_output(
        &["pm", "install", "-r", "-d", "--user", "0", remote],
        ADB_INSTALL_TIMEOUT,
    )
    .await
    .context("pm install")
}

/// `pm uninstall --user 0` the companion. "Not installed" counts as success.
pub async fn uninstall(adb: &Adb) -> Result<()> {
    let out = adb
        .shell_output(
            &["pm", "uninstall", "--user", "0", PACKAGE],
            ADB_INSTALL_TIMEOUT,
        )
        .await
        .context("pm uninstall")?;
    if install_ok(&out) || out.text.contains("not installed for") {
        return Ok(());
    }
    bail!("pm uninstall {PACKAGE} failed: {}", out.text.trim())
}

/// Installs the pushed APK at `remote`. A companion signed with another key can't be updated
/// in place (`INSTALL_FAILED_UPDATE_INCOMPATIBLE`): it is uninstalled and the install retried
/// once.
async fn install(adb: &Adb, remote: &str) -> Result<()> {
    let first = pm_install(adb, remote).await?;
    if install_ok(&first) {
        return Ok(());
    }
    if !first.text.contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE") {
        bail!("pm install failed: {}", first.text.trim());
    }
    tracing::warn!(
        output = first.text.trim(),
        "installed companion has another signature; uninstalling it"
    );
    uninstall(adb).await?;
    let second = pm_install(adb, remote).await?;
    if install_ok(&second) {
        return Ok(());
    }
    bail!(
        "pm install failed after uninstalling the old companion: {}",
        second.text.trim()
    )
}

/// Makes the installed companion (user 0) the embedded build: nothing if its APK's SHA-256
/// already matches, else push + `pm install -r -d`. The pushed APK is always removed.
pub async fn ensure(adb: &Adb) -> Result<Install> {
    let sha = companion_sha();
    let existing = installed_path(adb).await?;
    if let Some(path) = &existing {
        match adb.shell(&["sha256sum", path]).await {
            Ok(out) if out.split_whitespace().next() == Some(sha.as_str()) => {
                return Ok(Install::Current)
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, path, "could not hash the installed companion"),
        }
    }
    let remote = format!("/data/local/tmp/lantern-companion-{}.apk", &sha[..16]);
    let result = async {
        adb.push_bytes(COMPANION_APK, "lantern-companion", &remote)
            .await
            .context("push the companion apk")?;
        install(adb, &remote).await
    }
    .await;
    if let Err(error) = adb.shell(&["rm", "-f", &remote]).await {
        tracing::warn!(%error, remote, "could not remove the pushed companion apk");
    }
    result?;
    Ok(if existing.is_some() {
        Install::Updated
    } else {
        Install::Installed
    })
}

/// Lantern's state directory, `$XDG_STATE_HOME/lantern` (`~/.local/state/lantern`).
pub fn state_dir() -> Option<PathBuf> {
    Some(dirs::state_dir()?.join("lantern"))
}

/// The device record file of `serial` under `state_dir`. Characters outside `[A-Za-z0-9._:-]`
/// (and a leading `.`) become `_`, so a serial can never name a path outside `devices/`.
pub fn record_path(state_dir: &Path, serial: &str) -> PathBuf {
    let mut name: String = serial
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._:-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() || name.starts_with('.') {
        name.insert(0, '_');
    }
    state_dir.join("devices").join(format!("{name}.json"))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Writes `bytes` to `path` through a temp file in the same directory (created if needed),
/// fsyncs it, renames it over `path` and fsyncs the directory. The temp file never outlives a
/// failure.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::sync::atomic::AtomicU64;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().context("path has no parent")?;
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let name = path.file_name().context("path has no file name")?;
    let tmp = dir.join(format!(
        ".{}.tmp-{}-{}",
        name.to_string_lossy(),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut file =
            std::fs::File::create(&tmp).with_context(|| format!("create {}", tmp.display()))?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .with_context(|| format!("write {}", tmp.display()))?;
        std::fs::rename(&tmp, path)
            .with_context(|| format!("rename {} to {}", tmp.display(), path.display()))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return result;
    }
    if let Err(error) = std::fs::File::open(dir).and_then(|d| d.sync_all()) {
        tracing::debug!(%error, dir = %dir.display(), "directory fsync failed");
    }
    Ok(())
}

/// A phone's device record (`devices/<serial>.json`), as far as Lantern reads it. The file may
/// hold other keys; they are kept by every write.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
    /// Lantern set up this phone (installed the companion) and has not undone it.
    pub companion: bool,
    /// When Lantern first set it up (unix seconds).
    pub since: Option<u64>,
    /// Its friendly name.
    pub name: Option<String>,
    /// The user switched it off in Lantern.
    pub off: bool,
    /// It was the connected phone when lanternd last stopped (or still is).
    pub live: bool,
    /// When it last became ready (unix seconds).
    pub connected_at: Option<u64>,
    /// Lantern granted the companion notification access (written before the grant, cleared
    /// once a revoke is confirmed or a read shows the access gone with the setting off).
    pub notif_access: bool,
    /// The user ticked "Remember {name}'s PIN": a PIN he types that unlocks the phone is saved
    /// in the desktop's Secret Service, and used to unlock it by itself (Plan 7).
    pub remember_pin: bool,
    /// A saved PIN must not be used, and any saved item is owed a delete: set before an
    /// automatic attempt is handed on and after one failed (or may have been typed), and when
    /// the option is switched off or the phone removed. Never says whether an item exists.
    pub pin_rejected: bool,
}

/// `serial`'s device record; `None` when there is none or it is not a JSON object.
pub fn read_record(state_dir: &Path, serial: &str) -> Option<Record> {
    let text = std::fs::read_to_string(record_path(state_dir, serial)).ok()?;
    let serde_json::Value::Object(map) = serde_json::from_str(&text).ok()? else {
        return None;
    };
    let flag = |key: &str| map.get(key).and_then(|v| v.as_bool()) == Some(true);
    Some(Record {
        companion: flag("companion"),
        since: map.get("since").and_then(|v| v.as_u64()),
        name: map
            .get("name")
            .and_then(|v| v.as_str())
            .and_then(clean_name),
        off: flag("off"),
        live: flag("live"),
        connected_at: map.get("connected_at").and_then(|v| v.as_u64()),
        notif_access: flag("notif_access"),
        remember_pin: flag("remember_pin"),
        pin_rejected: flag("pin_rejected"),
    })
}

/// Edits `serial`'s device record with `f`. Creates `{}` if absent; keeps unknown keys; always
/// writes `"serial"`; temp + fsync + rename. Returns whether the file changed (nothing is
/// written when it would not). A record that isn't a JSON object is an error and stays as it is.
///
/// The read-modify-write holds an flock on `devices/.lock`, so a concurrent writer can't lose
/// this change (an `off` flag lost that way would connect a phone without the user's say-so).
/// Callers are lanternd's run loop (and the undo it runs) or the CLI while lanternd is down.
pub fn update_record(
    state_dir: &Path,
    serial: &str,
    f: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>),
) -> Result<bool> {
    use std::os::fd::AsRawFd;
    let path = record_path(state_dir, serial);
    let dir = path.parent().context("record path has no parent")?;
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let lock_path = dir.join(".lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .with_context(|| format!("open {}", lock_path.display()))?;
    // SAFETY: flock on a file descriptor we own; released when `lock` closes.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("lock {}", lock_path.display()));
    }
    let changed = update_record_locked(&path, serial, f);
    drop(lock);
    changed
}

/// [`update_record`]'s read-modify-write, with `devices/.lock` held.
fn update_record_locked(
    path: &Path,
    serial: &str,
    f: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>),
) -> Result<bool> {
    let path = path.to_path_buf();
    let before = match std::fs::read_to_string(&path) {
        Ok(text) => {
            match serde_json::from_str(&text)
                .with_context(|| format!("parse {}", path.display()))?
            {
                serde_json::Value::Object(map) => Some(map),
                _ => bail!("{} is not a JSON object", path.display()),
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
    };
    let mut map = before.clone().unwrap_or_default();
    f(&mut map);
    map.insert("serial".to_owned(), serial.into());
    if before.as_ref() == Some(&map) {
        return Ok(false);
    }
    write_atomic(&path, serde_json::Value::Object(map).to_string().as_bytes())?;
    Ok(true)
}

/// Sets `serial`'s `off` flag (creating its record if needed). Returns whether it changed.
pub fn set_off(state_dir: &Path, serial: &str, off: bool) -> Result<bool> {
    update_record(state_dir, serial, |map| {
        map.insert("off".to_owned(), off.into());
    })
}

/// Sets `serial`'s `notif_access` flag (creating its record if needed), under the record lock.
/// Returns whether it changed.
pub fn set_notif_access(state_dir: &Path, serial: &str, on: bool) -> Result<bool> {
    update_record(state_dir, serial, |map| {
        map.insert("notif_access".to_owned(), on.into());
    })
}

/// Sets `serial`'s `remember_pin` (creating its record if needed). Returns whether it changed.
pub fn set_remember_pin(state_dir: &Path, serial: &str) -> Result<bool> {
    update_record(state_dir, serial, |map| {
        map.insert("remember_pin".to_owned(), true.into());
    })
}

/// The option switched off (or the phone removed): in one locked write, removes
/// `remember_pin` and sets `pin_rejected`, so a saved item is owed a delete before the wallet
/// is asked. Returns whether the record changed.
pub fn forget_pin_record(state_dir: &Path, serial: &str) -> Result<bool> {
    update_record(state_dir, serial, |map| {
        map.remove("remember_pin");
        map.insert("pin_rejected".to_owned(), true.into());
    })
}

/// Sets `serial`'s `pin_rejected`. Returns whether it changed.
pub fn set_pin_rejected(state_dir: &Path, serial: &str) -> Result<bool> {
    update_record(state_dir, serial, |map| {
        map.insert("pin_rejected".to_owned(), true.into());
    })
}

/// Removes `serial`'s `pin_rejected`; with `only_if_off`, only when the same locked
/// read-modify-write finds no `remember_pin: true` (a delete confirmed while the option is
/// off). Returns whether the record changed.
pub fn clear_pin_rejected(state_dir: &Path, serial: &str, only_if_off: bool) -> Result<bool> {
    update_record(state_dir, serial, |map| {
        let on = map.get("remember_pin").and_then(|v| v.as_bool()) == Some(true);
        if !(only_if_off && on) {
            map.remove("pin_rejected");
        }
    })
}

/// Removes `serial`'s `pin_rejected` only when the same locked read-modify-write finds
/// `remember_pin: true` (Decision 16: the clear after an automatic attempt that spent
/// nothing). Returns whether the record changed.
pub fn clear_pin_rejected_if_on(state_dir: &Path, serial: &str) -> Result<bool> {
    update_record(state_dir, serial, |map| {
        if map.get("remember_pin").and_then(|v| v.as_bool()) == Some(true) {
            map.remove("pin_rejected");
        }
    })
}

/// Sets `serial`'s `live` flag (creating its record if needed); `true` also sets
/// `connected_at` to now. Returns whether the record changed.
pub fn set_live(state_dir: &Path, serial: &str, live: bool) -> Result<bool> {
    update_record(state_dir, serial, |map| {
        map.insert("live".to_owned(), live.into());
        if live {
            map.insert("connected_at".to_owned(), unix_now().into());
        }
    })
}

/// Every phone with a device record: its `"serial"` key, else (records from before that key)
/// the file stem. Sorted, without duplicates; temp files are skipped.
pub fn known_serials(state_dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(state_dir.join("devices")) else {
        return Vec::new();
    };
    let mut serials: Vec<String> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let file = path.file_name()?.to_str()?;
            let stem = file.strip_suffix(".json")?;
            if file.starts_with('.') || stem.is_empty() {
                return None;
            }
            let from_key = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .and_then(|json| json.get("serial")?.as_str().map(str::to_owned))
                .filter(|serial| !serial.is_empty());
            Some(from_key.unwrap_or_else(|| stem.to_owned()))
        })
        .collect();
    serials.sort();
    serials.dedup();
    serials
}

/// Records that Lantern set up `serial`: sets `companion:true` and `since` (if missing) in its
/// device record, keeping every other key. Returns true when the record lacked
/// `companion:true` (no record, one written by the flags, or one whose setup was undone): the
/// caller then tells the user. A record that already says so is left untouched.
pub fn record_setup(state_dir: &Path, serial: &str, i: Install) -> Result<bool> {
    if read_record(state_dir, serial).is_some_and(|r| r.companion) {
        return Ok(false);
    }
    update_record(state_dir, serial, |map| {
        map.insert("companion".to_owned(), true.into());
        if !map.get("since").is_some_and(|v| v.is_u64()) {
            map.insert("since".to_owned(), unix_now().into());
        }
    })?;
    tracing::debug!(serial, install = ?i, path = %record_path(state_dir, serial).display(), "device record written");
    Ok(true)
}

/// The longest phone name kept, in chars.
const MAX_NAME: usize = 64;

/// A phone name as read from a setting or property: trimmed, control characters dropped, at
/// most [`MAX_NAME`] chars. Empty and `null` (an unset setting) give `None`.
pub fn clean_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed == "null" {
        return None;
    }
    let name: String = trimmed
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// One `adb shell` read for the phone name, cleaned; `None` on any failure.
async fn read_name_part(adb: &Adb, args: &[&str]) -> Option<String> {
    match adb.shell_output(args, ADB_CALL_TIMEOUT).await {
        Ok(out) if out.success => clean_name(&out.text),
        Ok(_) => None,
        Err(error) => {
            tracing::debug!(
                serial = adb.serial(),
                ?args,
                error = format!("{error:#}"),
                "phone name read failed"
            );
            None
        }
    }
}

/// The phone's friendly name: `settings get global device_name` ("Xiaomi 11T Pro"), else
/// `ro.product.marketname`, else `<manufacturer> <model>`.
pub async fn read_phone_name(adb: &Adb) -> Option<String> {
    if let Some(name) = read_name_part(adb, &["settings", "get", "global", "device_name"]).await {
        return Some(name);
    }
    if let Some(name) = read_name_part(adb, &["getprop", "ro.product.marketname"]).await {
        return Some(name);
    }
    let maker = read_name_part(adb, &["getprop", "ro.product.manufacturer"]).await;
    let model = read_name_part(adb, &["getprop", "ro.product.model"]).await;
    let both: Vec<String> = [maker, model].into_iter().flatten().collect();
    clean_name(&both.join(" "))
}

/// Sets `"name"` in `serial`'s existing device record, keeping every other key (through
/// [`update_record`]). Returns whether the record changed. Without a record it does nothing
/// (`Ok(false)`): the name is recorded once Lantern set the phone up.
pub fn record_name(state_dir: &Path, serial: &str, name: &str) -> Result<bool> {
    if !record_path(state_dir, serial).exists() {
        return Ok(false);
    }
    update_record(state_dir, serial, |map| {
        map.insert("name".to_owned(), name.into());
    })
}

/// The recorded name of `serial`, if its device record has a non-empty one.
pub fn device_name(state_dir: &Path, serial: &str) -> Option<String> {
    read_record(state_dir, serial)?.name
}

/// Looks up a phone's display name by serial.
pub type Names = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// [`Names`] over the device records in `state_dir`.
pub fn names_in(state_dir: PathBuf) -> Names {
    Arc::new(move |serial| device_name(&state_dir, serial))
}

/// [`Names`] over the device records in [`state_dir`] (none without one).
pub fn names() -> Names {
    match state_dir() {
        Some(dir) => names_in(dir),
        None => Arc::new(|_| None),
    }
}

/// The summary of the first-setup notice.
pub const SETUP_SUMMARY: &str = "Lantern set up your phone";
/// The summary of the notice that the companion could not be installed.
pub const FAILURE_SUMMARY: &str = "Lantern couldn't install its companion app";

fn setup_body(serial: &str, notifications: bool) -> String {
    let mut body = format!(
        "Installed the Lantern companion app (keyboard and app list) on {serial}. \
         Run `lantern undo-setup` to remove it."
    );
    if notifications {
        body.push_str(
            " It can also show the phone's notifications here: switch that off with \
             \"Show phone notifications\" in Lantern's tray menu.",
        );
    }
    body
}

/// The one-time notice after Lantern granted notification access on a phone it had already set
/// up: (summary, body). `name` is the phone's recorded name, else its serial. The summary is
/// shown as plain text; the body carries no name.
pub fn notif_notice(name: &str) -> (String, String) {
    (
        format!("Lantern now shows your {name}'s notifications here"),
        "Switch it off with \"Show phone notifications\" in Lantern's tray menu.".to_owned(),
    )
}

/// The companion's notification listener, as `cmd notification` takes it.
pub const LISTENER: &str = "dev.lantern.companion/.Notifs";
/// The same listener as `enabled_notification_listeners` lists it.
pub const LISTENER_FULL: &str = "dev.lantern.companion/dev.lantern.companion.Notifs";
/// The whole access step's bound inside a session start; past it the step counts as
/// unconfirmed.
pub const ACCESS_LIMIT: Duration = Duration::from_secs(5);
/// How often, and for how long, the listener list is read back after a change.
const READBACK_EVERY: Duration = Duration::from_millis(250);
const READBACK_FOR: Duration = Duration::from_secs(3);

/// Whether the `enabled_notification_listeners` value `list` holds the companion's listener
/// (either form). `null` and an empty list hold nothing.
pub fn listener_listed(list: &str) -> bool {
    list.split(':')
        .map(str::trim)
        .any(|entry| entry == LISTENER || entry == LISTENER_FULL)
}

/// What the access step does at a session start (the plan's Decision 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessStep {
    /// Record true, `allow_listener`, read back.
    Grant,
    /// Listed already but not recorded: write the record true, nothing on the phone.
    Adopt,
    /// `disallow_listener`, read back, then record false.
    Revoke,
    /// Not listed but recorded: write the record false, nothing on the phone.
    Forget,
    /// The list could not be read with the setting on: nothing changes; "not confirmed".
    Unknown,
    Nothing,
}

/// The access step for the `notifications` setting (`wanted`), the record's `notif_access`
/// (`recorded`), whether the companion is installed (`companion`) and the connection's one
/// tri-state read of the listener list (`listed`; `None` = unreadable). The setting decides:
/// on and not listed grants, off and listed revokes. The record never decides whether a grant
/// is tried; it only lets an unreadable list still be revoked, and is kept in step.
pub fn access_step(
    wanted: bool,
    recorded: bool,
    companion: bool,
    listed: Option<bool>,
) -> AccessStep {
    match (wanted, companion, listed, recorded) {
        (true, false, _, _) => AccessStep::Nothing,
        (true, true, Some(false), _) => AccessStep::Grant,
        (true, true, Some(true), false) => AccessStep::Adopt,
        (true, true, Some(true), true) => AccessStep::Nothing,
        (true, true, None, _) => AccessStep::Unknown,
        (false, _, Some(true), _) => AccessStep::Revoke,
        (false, _, None, true) => AccessStep::Revoke,
        (false, _, Some(false), true) => AccessStep::Forget,
        (false, _, Some(false) | None, false) => AccessStep::Nothing,
    }
}

/// Reads `enabled_notification_listeners` of user 0 (the user the commands target):
/// `Some(listed)` from a successful read, `None` when the read failed (adb error or non-zero
/// exit), which counts as neither.
pub async fn read_listener_listed(adb: &Adb) -> Option<bool> {
    let args = [
        "settings",
        "--user",
        "0",
        "get",
        "secure",
        "enabled_notification_listeners",
    ];
    match adb.shell_output(&args, ADB_CALL_TIMEOUT).await {
        Ok(out) if out.success => Some(listener_listed(&out.text)),
        Ok(_) => {
            tracing::debug!(serial = adb.serial(), "listener list read failed");
            None
        }
        Err(error) => {
            tracing::debug!(
                serial = adb.serial(),
                error = format!("{error:#}"),
                "listener list read failed"
            );
            None
        }
    }
}

/// Reads the list every [`READBACK_EVERY`] for up to [`READBACK_FOR`] until it shows the
/// listener `listed` (true) or absent (false). Only a successful read counts.
async fn readback(adb: &Adb, listed: bool) -> bool {
    let deadline = tokio::time::Instant::now() + READBACK_FOR;
    loop {
        if read_listener_listed(adb).await == Some(listed) {
            return true;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return false;
        }
        tokio::time::sleep(READBACK_EVERY.min(deadline - now)).await;
    }
}

/// Why a `cmd notification` call did not succeed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CmdError {
    /// The command ran and reported a failure (non-zero exit or output): its first line.
    Reported(String),
    /// adb itself failed or timed out, so whether the command ran is unknown: its first line.
    Adb(String),
}

impl CmdError {
    /// The first line, for a log or a note.
    pub fn line(&self) -> &str {
        match self {
            CmdError::Reported(line) | CmdError::Adb(line) => line,
        }
    }
}

/// `cmd notification allow_listener|disallow_listener <LISTENER> 0`. Success is exit 0 with no
/// output.
pub async fn listener_cmd(adb: &Adb, allow: bool) -> Result<(), CmdError> {
    let verb = if allow {
        "allow_listener"
    } else {
        "disallow_listener"
    };
    let args = ["cmd", "notification", verb, LISTENER, "0"];
    match adb.shell_output(&args, ADB_CALL_TIMEOUT).await {
        Ok(out) if out.success && out.text.trim().is_empty() => Ok(()),
        Ok(out) => Err(CmdError::Reported(
            out.text
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("failed with no output")
                .to_owned(),
        )),
        Err(error) => Err(CmdError::Adb(
            format!("{error:#}").lines().next().unwrap_or("").to_owned(),
        )),
    }
}

/// Takes the companion's notification access back: `disallow_listener`, then reads back until
/// the listener is absent. `Err` (first line) if the command failed or the removal was not
/// confirmed.
pub async fn revoke_access(adb: &Adb) -> Result<(), String> {
    listener_cmd(adb, false)
        .await
        .map_err(|error| format!("disallow_listener: {}", error.line()))?;
    if readback(adb, false).await {
        Ok(())
    } else {
        Err("removal not confirmed".to_owned())
    }
}

/// Writes `notif_access` back to false after a grant that was not read back listed (R15: the
/// record is true only when the phone's list was read back holding the companion). Logs no
/// phone text; a failed write is only logged.
fn unconfirm_grant(state_dir: &Path, serial: &str) {
    match set_notif_access(state_dir, serial, false) {
        Ok(_) => tracing::info!(serial, "notification access not read back; record false"),
        Err(error) => tracing::warn!(
            serial,
            error = format!("{error:#}"),
            "notification access record not written back"
        ),
    }
}

/// Armed by [`Setup::grant`] right after it writes the record true; disarmed only by a
/// confirmed read-back ([`Self::confirm`]). Dropped armed — an unconfirmed read-back, a failed
/// or lost `allow_listener`, the access limit's cut-off, or the whole session start dropped
/// part-way (device offline, Disconnect, a switch to another phone, lanternd stopping) — it
/// writes the record back to false (R15) through [`unconfirm_grant`]: one synchronous
/// read-modify-write under the record lock that touches only `notif_access`, with no adb call
/// and no await.
struct GrantGuard<'a> {
    state_dir: &'a Path,
    serial: &'a str,
    armed: bool,
}

impl<'a> GrantGuard<'a> {
    fn arm(state_dir: &'a Path, serial: &'a str) -> Self {
        Self {
            state_dir,
            serial,
            armed: true,
        }
    }

    /// The read-back showed the listener: the record stays true.
    fn confirm(mut self) {
        self.armed = false;
    }
}

impl Drop for GrantGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            unconfirm_grant(self.state_dir, self.serial);
        }
    }
}

/// What [`Setup::prepare`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// What [`ensure`] did; `None` when it failed (the session starts without the companion).
    pub install: Option<Install>,
    /// Why notifications can't work on this connection, from the access step (for status).
    pub notif_note: Option<String>,
}

type Notifier = Box<dyn Fn(&str, &str) + Send + Sync>;

/// The daemon's companion step before every session start, with its once-per-run state.
pub struct Setup {
    state_dir: Option<PathBuf>,
    notify: Notifier,
    /// Phones whose companion failure has been notified this run (once per phone).
    failure_notified: Mutex<HashSet<String>>,
    /// The access step's bound ([`ACCESS_LIMIT`]; tests shorten it).
    access_limit: Duration,
}

impl Setup {
    /// `notify(summary, body)` shows a desktop notification (tests record instead).
    pub fn new(
        state_dir: Option<PathBuf>,
        notify: impl Fn(&str, &str) + Send + Sync + 'static,
    ) -> Self {
        Self {
            state_dir,
            notify: Box::new(notify),
            failure_notified: Mutex::new(HashSet::new()),
            access_limit: ACCESS_LIMIT,
        }
    }

    /// The same setup with the access step bounded by `limit` instead of [`ACCESS_LIMIT`] (for
    /// tests of a hung adb, which then need not wait the real 5 s).
    pub fn with_access_limit(mut self, limit: Duration) -> Self {
        self.access_limit = limit;
        self
    }

    /// The daemon's setup: `~/.local/state/lantern`, notifications through `notify-send`.
    pub fn desktop() -> Self {
        Self::new(state_dir(), |summary, body| {
            crate::notify::send(summary, body, None)
        })
    }

    /// Reads the phone's name into its device record (right after [`record_setup`]); a failure
    /// is only logged.
    async fn record_name(&self, adb: &Adb, state_dir: &Path) {
        let serial = adb.serial();
        let Some(name) = read_phone_name(adb).await else {
            tracing::info!(serial, "phone name unknown");
            return;
        };
        match record_name(state_dir, serial, &name) {
            Ok(changed) => tracing::info!(serial, name, changed, "phone name"),
            Err(error) => tracing::warn!(
                serial,
                error = format!("{error:#}"),
                "phone name not recorded"
            ),
        }
    }

    /// Runs [`ensure`], records the device and its name, then runs the notification access
    /// step for the `notifications` setting (see [`access_step`]) within the access limit
    /// ([`ACCESS_LIMIT`]); never fails the session start. The first record for a serial
    /// notifies the user. A companion failure is logged in full and notified (first line) once
    /// per phone per daemon run; the session then starts without the companion.
    pub async fn prepare(&self, adb: &Adb, notifications: bool) -> Prepared {
        self.prepare_with(adb, || notifications).await
    }

    /// [`Self::prepare`] with the `notifications` setting read where it is used (M4): for the
    /// setup notice when the install is done, then once for the access step (grant/revoke,
    /// its notice and the note), so a switch during a long install counts.
    pub async fn prepare_with(&self, adb: &Adb, notifications: impl Fn() -> bool) -> Prepared {
        let mut first_setup = false;
        let install = self.install(adb, &notifications, &mut first_setup).await;
        let notifications = notifications();
        let notif_note = match &self.state_dir {
            Some(state_dir) => {
                let access = self.access(adb, state_dir, notifications, install, first_setup);
                match tokio::time::timeout(self.access_limit, access).await {
                    Ok(note) => note,
                    Err(_) => {
                        // A grant cut off here has already written its record back (its
                        // GrantGuard dropped with the step). Anything else stays as it stands:
                        // the next connection reads the phone again.
                        tracing::warn!(serial = adb.serial(), "notification access step timed out");
                        notifications.then(|| "notification access not confirmed".to_owned())
                    }
                }
            }
            None if notifications && install.is_none() => Some("companion unavailable".to_owned()),
            None => None,
        };
        Prepared {
            install,
            notif_note,
        }
    }

    /// The access step (see [`Self::prepare`]): one read of the listener list, then
    /// [`access_step`]; returns the note for status.
    async fn access(
        &self,
        adb: &Adb,
        state_dir: &Path,
        wanted: bool,
        install: Option<Install>,
        first_setup: bool,
    ) -> Option<String> {
        let serial = adb.serial();
        let companion = install.is_some();
        if wanted && !companion {
            // Nothing to grant to; the list is not read.
            return Some("companion unavailable".to_owned());
        }
        let recorded = read_record(state_dir, serial).is_some_and(|r| r.notif_access);
        let listed = read_listener_listed(adb).await;
        let step = access_step(wanted, recorded, companion, listed);
        tracing::debug!(serial, ?step, recorded, ?listed, "notification access step");
        match step {
            AccessStep::Nothing => None,
            AccessStep::Unknown => {
                tracing::warn!(serial, "listener list unreadable; access unchanged");
                Some("notification access not confirmed".to_owned())
            }
            AccessStep::Grant => self.grant(adb, state_dir, first_setup).await,
            AccessStep::Adopt => {
                match set_notif_access(state_dir, serial, true) {
                    Ok(_) => {
                        tracing::info!(serial, "notification access already granted; recorded");
                        if !first_setup {
                            self.notif_notice(state_dir, serial);
                        }
                    }
                    Err(error) => tracing::warn!(
                        serial,
                        error = format!("{error:#}"),
                        "notification access granted but not recorded"
                    ),
                }
                None
            }
            AccessStep::Forget => {
                match set_notif_access(state_dir, serial, false) {
                    Ok(_) => tracing::info!(serial, "notification access gone; record cleared"),
                    Err(error) => tracing::warn!(
                        serial,
                        error = format!("{error:#}"),
                        "notification access record not cleared"
                    ),
                }
                None
            }
            AccessStep::Revoke => {
                match revoke_access(adb).await {
                    Ok(()) => match set_notif_access(state_dir, serial, false) {
                        Ok(_) => tracing::info!(serial, "notification access removed"),
                        Err(error) => tracing::warn!(
                            serial,
                            error = format!("{error:#}"),
                            "notification access removed but not recorded"
                        ),
                    },
                    // The record stays as it is: the next connection reads the phone again.
                    Err(error) => tracing::warn!(
                        serial,
                        error,
                        "notification access not removed; retrying next connection"
                    ),
                }
                None
            }
        }
    }

    /// Shows [`notif_notice`] for `serial` (its recorded name, else the serial).
    fn notif_notice(&self, state_dir: &Path, serial: &str) {
        let name = device_name(state_dir, serial).unwrap_or_else(|| serial.to_owned());
        let (summary, body) = notif_notice(&name);
        (self.notify)(&summary, &body);
    }

    /// Grants notification access: recorded first, then `allow_listener`, then read back. The
    /// record stays true only when the read-back shows the listener (R15); otherwise it is
    /// written back to false, so a grant that lands later is adopted with the notice at the
    /// next connection. A confirmed grant shows [`notif_notice`] unless this connection showed
    /// the setup notice (which already says it). From the record write to a confirmed read-back
    /// a [`GrantGuard`] is armed, so every other way out (this future dropped with it) writes
    /// the record back.
    async fn grant(&self, adb: &Adb, state_dir: &Path, first_setup: bool) -> Option<String> {
        let serial = adb.serial();
        if let Err(error) = set_notif_access(state_dir, serial, true) {
            // Not recorded, so the phone is not changed.
            tracing::warn!(
                serial,
                error = format!("{error:#}"),
                "notification access not recorded; not granting"
            );
            return Some("notification access not granted: device record not written".to_owned());
        }
        let guard = GrantGuard::arm(state_dir, serial);
        let note = match listener_cmd(adb, true).await {
            Ok(()) if readback(adb, true).await => None,
            Ok(()) => {
                tracing::warn!(serial, "notification access not confirmed");
                Some("notification access not confirmed".to_owned())
            }
            Err(CmdError::Reported(line)) => {
                // A definite failure: the phone was not changed.
                tracing::warn!(serial, error = line, "notification access not granted");
                Some(format!("notification access not granted: {line}"))
            }
            Err(CmdError::Adb(line)) => {
                // It may have landed; the next connection reads the phone and adopts it.
                tracing::warn!(serial, error = line, "notification access not confirmed");
                Some("notification access not confirmed".to_owned())
            }
        };
        if note.is_some() {
            drop(guard); // written back to false
            return note; // no notice before it is confirmed
        }
        guard.confirm();
        tracing::info!(serial, "notification access granted");
        if !first_setup {
            self.notif_notice(state_dir, serial);
        }
        None
    }

    /// [`ensure`] plus the device record (see [`Self::prepare`]); sets `first_setup` when this
    /// call wrote the first record (and showed the setup notice).
    async fn install(
        &self,
        adb: &Adb,
        notifications: &impl Fn() -> bool,
        first_setup: &mut bool,
    ) -> Option<Install> {
        let serial = adb.serial();
        match ensure(adb).await {
            Ok(install) => {
                match install {
                    Install::Current => tracing::info!(serial, "companion current"),
                    Install::Installed => tracing::info!(serial, "companion installed"),
                    Install::Updated => tracing::info!(serial, "companion updated"),
                }
                let Some(state_dir) = &self.state_dir else {
                    tracing::warn!("no state directory; device record not written");
                    return Some(install);
                };
                match record_setup(state_dir, serial, install) {
                    Ok(first) => {
                        if first {
                            *first_setup = true;
                            (self.notify)(SETUP_SUMMARY, &setup_body(serial, notifications()));
                        }
                        self.record_name(adb, state_dir).await;
                    }
                    Err(error) => {
                        tracing::warn!(serial, error = format!("{error:#}"), "device record")
                    }
                }
                Some(install)
            }
            Err(error) => {
                let full = format!("{error:#}");
                tracing::error!(
                    serial,
                    error = full,
                    "could not install the companion; starting without it"
                );
                let first_for_phone = self
                    .failure_notified
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(serial.to_owned());
                if first_for_phone {
                    let first = full.lines().next().unwrap_or_default();
                    (self.notify)(FAILURE_SUMMARY, first);
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "lantern-companion-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn listener_listed_reads_both_forms() {
        assert!(listener_listed(
            "a/b.C:dev.lantern.companion/dev.lantern.companion.Notifs"
        ));
        assert!(listener_listed("dev.lantern.companion/.Notifs"));
        assert!(listener_listed(" a/b.C : dev.lantern.companion/.Notifs \n"));
        assert!(!listener_listed("null"));
        assert!(!listener_listed(""));
        assert!(!listener_listed("null\n"));
        assert!(!listener_listed("dev.lantern.companion/.NotifsX"));
        assert!(!listener_listed("a/b.C:x.dev.lantern.companion/.Notifs"));
        assert_eq!(LISTENER, "dev.lantern.companion/.Notifs");
        assert_eq!(
            LISTENER_FULL,
            "dev.lantern.companion/dev.lantern.companion.Notifs"
        );
    }

    /// All 24 combinations, row by row as the plan's Decision 3 table gives them. The record
    /// never decides whether a grant is tried; the one read of the list does.
    #[test]
    fn access_step_table() {
        use AccessStep::*;
        let mut seen = 0;
        for wanted in [false, true] {
            for companion in [false, true] {
                for listed in [None, Some(false), Some(true)] {
                    for recorded in [false, true] {
                        let expected = match (wanted, companion, listed, recorded) {
                            (true, false, _, _) => Nothing,
                            (true, true, Some(false), _) => Grant,
                            (true, true, Some(true), false) => Adopt,
                            (true, true, Some(true), true) => Nothing,
                            (true, true, None, _) => Unknown,
                            (false, _, Some(true), _) => Revoke,
                            (false, _, None, true) => Revoke,
                            (false, _, Some(false), true) => Forget,
                            (false, _, Some(false) | None, false) => Nothing,
                        };
                        assert_eq!(
                            access_step(wanted, recorded, companion, listed),
                            expected,
                            "wanted={wanted} companion={companion} listed={listed:?} \
                             recorded={recorded}"
                        );
                        seen += 1;
                    }
                }
            }
        }
        assert_eq!(seen, 24);
        // Spelled out: a recorded grant that is gone from the phone is granted again, and a
        // grant made by hand is adopted.
        assert_eq!(access_step(true, true, true, Some(false)), Grant);
        assert_eq!(access_step(true, false, true, Some(true)), Adopt);
        assert_eq!(access_step(true, true, true, None), Unknown);
        assert_eq!(access_step(true, false, false, Some(false)), Nothing);
        assert_eq!(access_step(false, false, false, Some(true)), Revoke);
        assert_eq!(access_step(false, true, true, None), Revoke);
        assert_eq!(access_step(false, true, true, Some(false)), Forget);
        assert_eq!(access_step(false, false, true, None), Nothing);
        assert_eq!(ACCESS_LIMIT, std::time::Duration::from_secs(5));
    }

    /// N1: the production access step is bounded at 5 s: `ACCESS_LIMIT` is 5 s and the setup
    /// the daemon builds (`new`, which `desktop` uses) is bounded by it.
    #[test]
    fn production_access_limit_is_five_seconds() {
        assert_eq!(ACCESS_LIMIT, Duration::from_secs(5));
        assert_eq!(Setup::new(None, |_, _| {}).access_limit, ACCESS_LIMIT);
    }

    #[test]
    fn notif_access_roundtrips_keeping_keys() {
        let state = scratch("notif");
        let path = record_path(&state, "20e9318");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"companion":true,"since":42,"extra":[1]}"#).unwrap();
        assert!(!read_record(&state, "20e9318").unwrap().notif_access);
        assert!(set_notif_access(&state, "20e9318", true).unwrap());
        assert!(
            !set_notif_access(&state, "20e9318", true).unwrap(),
            "no change"
        );
        assert!(read_record(&state, "20e9318").unwrap().notif_access);
        assert_eq!(
            raw(&state, "20e9318"),
            serde_json::json!({"companion": true, "since": 42, "extra": [1],
                "notif_access": true, "serial": "20e9318"})
        );
        assert!(set_notif_access(&state, "20e9318", false).unwrap());
        let record = read_record(&state, "20e9318").unwrap();
        assert!(!record.notif_access && record.companion);
        assert_eq!(
            raw(&state, "20e9318")["notif_access"],
            serde_json::json!(false)
        );
        assert_eq!(files_in(&state.join("devices")), ["20e9318.json"]);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn notices_name_the_phone_and_the_tray_row() {
        assert_eq!(
            notif_notice("Xiaomi 11T Pro"),
            (
                "Lantern now shows your Xiaomi 11T Pro's notifications here".to_owned(),
                "Switch it off with \"Show phone notifications\" in Lantern's tray menu."
                    .to_owned()
            )
        );
        assert!(
            !notif_notice("A & B").1.contains("A & B"),
            "the body has no name"
        );
        assert!(setup_body("s", true).ends_with(
            " It can also show the phone's notifications here: switch that off with \
             \"Show phone notifications\" in Lantern's tray menu."
        ));
        assert!(!setup_body("s", false).contains("notifications"));
    }

    /// The failure notice comes once per phone per run: a second failing phone gets its own.
    #[tokio::test]
    async fn failure_notice_once_per_phone() {
        let notes: Arc<std::sync::Mutex<Vec<(String, String)>>> = Default::default();
        let sink = notes.clone();
        let setup = Setup::new(None, move |summary: &str, body: &str| {
            sink.lock()
                .unwrap()
                .push((summary.to_owned(), body.to_owned()));
        });
        // No such program: every adb call fails to spawn, so `ensure` fails.
        let missing = scratch("no-adb").join("adb");
        let a = Adb::with_program(&missing, "a");
        let b = Adb::with_program(&missing, "b");
        assert!(setup.prepare(&a, false).await.install.is_none());
        assert!(setup.prepare(&a, false).await.install.is_none());
        assert_eq!(
            notes.lock().unwrap().len(),
            1,
            "{:?}",
            notes.lock().unwrap()
        );
        assert!(setup.prepare(&b, false).await.install.is_none());
        assert!(setup.prepare(&a, false).await.install.is_none());
        let notes = notes.lock().unwrap().clone();
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes.iter().all(|(summary, _)| summary == FAILURE_SUMMARY));
    }

    #[test]
    fn record_setup_first_time_only() {
        let state = scratch("record");
        assert!(record_setup(&state, "20e9318", Install::Installed).unwrap());
        let first = std::fs::read_to_string(record_path(&state, "20e9318")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&first).unwrap();
        assert_eq!(json["companion"], serde_json::json!(true));
        assert!(json["since"].is_u64(), "{first}");
        assert_eq!(json["serial"], serde_json::json!("20e9318"));
        assert_eq!(json.as_object().unwrap().len(), 3, "{first}");
        assert!(!record_setup(&state, "20e9318", Install::Current).unwrap());
        assert!(!record_setup(&state, "20e9318", Install::Updated).unwrap());
        // The existing record is kept as it was.
        assert_eq!(
            std::fs::read_to_string(record_path(&state, "20e9318")).unwrap(),
            first
        );
        assert!(record_setup(&state, "192.168.1.5:5555", Install::Current).unwrap());
        // No temp files are left behind.
        let names = files_in(&state.join("devices"));
        assert_eq!(names.len(), 2, "{names:?}");
        let _ = std::fs::remove_dir_all(&state);
    }

    /// The files in `dir`, sorted, without `update_record`'s `.lock`.
    fn files_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name != ".lock")
            .collect();
        names.sort();
        names
    }

    fn raw(state: &Path, serial: &str) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(record_path(state, serial)).unwrap()).unwrap()
    }

    /// R3: two writers' read-modify-writes of one record never lose each other's flag (lanternd's
    /// loop and its undo, or the CLI): `devices/.lock` serializes them.
    #[test]
    fn concurrent_flag_updates_both_survive() {
        let state = scratch("lock");
        for round in 0..200u32 {
            let (off, live) = (round % 2 == 0, round % 3 == 0);
            let barrier = Arc::new(std::sync::Barrier::new(2));
            let writers: Vec<_> = [true, false]
                .into_iter()
                .map(|is_off| {
                    let (state, barrier) = (state.clone(), barrier.clone());
                    std::thread::spawn(move || {
                        barrier.wait();
                        if is_off {
                            set_off(&state, "dev", off).unwrap();
                        } else {
                            set_live(&state, "dev", live).unwrap();
                        }
                    })
                })
                .collect();
            for writer in writers {
                writer.join().unwrap();
            }
            let record = read_record(&state, "dev").unwrap();
            assert_eq!((record.off, record.live), (off, live), "round {round}");
        }
        // The lock file is not a record.
        assert!(state.join("devices").join(".lock").exists());
        assert_eq!(known_serials(&state), vec!["dev".to_owned()]);
        let _ = std::fs::remove_dir_all(state);
    }

    #[test]
    fn record_flags_roundtrip_keep_unknown_keys() {
        let state = scratch("flags");
        let path = record_path(&state, "20e9318");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"companion":true,"since":42,"extra":[1]}"#).unwrap();
        assert_eq!(
            read_record(&state, "20e9318"),
            Some(Record {
                companion: true,
                since: Some(42),
                ..Record::default()
            })
        );
        assert!(set_off(&state, "20e9318", true).unwrap());
        assert!(!set_off(&state, "20e9318", true).unwrap(), "no change");
        assert!(set_live(&state, "20e9318", true).unwrap());
        let json = raw(&state, "20e9318");
        assert_eq!(json["extra"], serde_json::json!([1]));
        assert_eq!(json["since"], serde_json::json!(42));
        assert_eq!(json["serial"], serde_json::json!("20e9318"));
        assert_eq!(json["companion"], serde_json::json!(true));
        assert!(json["connected_at"].is_u64(), "{json}");
        let record = read_record(&state, "20e9318").unwrap();
        assert!(record.companion && record.off && record.live);
        assert_eq!(record.since, Some(42));
        assert!(record.connected_at.is_some());
        // live:false keeps the last connected_at.
        assert!(set_live(&state, "20e9318", false).unwrap());
        assert!(set_off(&state, "20e9318", false).unwrap());
        let after = read_record(&state, "20e9318").unwrap();
        assert!(!after.live && !after.off);
        assert_eq!(after.connected_at, record.connected_at);
        assert_eq!(files_in(&state.join("devices")), ["20e9318.json"]);
        let _ = std::fs::remove_dir_all(&state);
    }

    /// Plan 7: `remember_pin` and `pin_rejected` are written `true` or removed, never `false`;
    /// every other key stays.
    #[test]
    fn pin_keys_roundtrip_and_are_omitted_when_false() {
        let state = scratch("pinkeys");
        let path = record_path(&state, "20e9318");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"companion":true,"extra":[1]}"#).unwrap();
        let record = read_record(&state, "20e9318").unwrap();
        assert!(!record.remember_pin && !record.pin_rejected, "{record:?}");

        assert!(set_remember_pin(&state, "20e9318").unwrap());
        assert!(!set_remember_pin(&state, "20e9318").unwrap(), "no change");
        let json = raw(&state, "20e9318");
        assert_eq!(json["remember_pin"], serde_json::json!(true), "{json}");
        assert!(json.get("pin_rejected").is_none(), "{json}");
        let record = read_record(&state, "20e9318").unwrap();
        assert!(record.remember_pin && !record.pin_rejected, "{record:?}");
        // Option on: the clear "only if off" changes nothing.
        assert!(!clear_pin_rejected(&state, "20e9318", true).unwrap());

        assert!(forget_pin_record(&state, "20e9318").unwrap());
        let json = raw(&state, "20e9318");
        assert!(json.get("remember_pin").is_none(), "{json}");
        assert_eq!(json["pin_rejected"], serde_json::json!(true), "{json}");
        let record = read_record(&state, "20e9318").unwrap();
        assert!(!record.remember_pin && record.pin_rejected, "{record:?}");

        // Option off now: the clear removes the key (never writes `false`).
        assert!(clear_pin_rejected(&state, "20e9318", true).unwrap());
        let json = raw(&state, "20e9318");
        assert!(json.get("pin_rejected").is_none(), "{json}");
        assert!(json.get("remember_pin").is_none(), "{json}");
        let record = read_record(&state, "20e9318").unwrap();
        assert!(!record.remember_pin && !record.pin_rejected, "{record:?}");

        assert!(set_pin_rejected(&state, "20e9318").unwrap());
        assert!(read_record(&state, "20e9318").unwrap().pin_rejected);
        assert!(clear_pin_rejected(&state, "20e9318", false).unwrap());
        assert!(!read_record(&state, "20e9318").unwrap().pin_rejected);

        let json = raw(&state, "20e9318");
        assert_eq!(json["extra"], serde_json::json!([1]));
        assert_eq!(json["companion"], serde_json::json!(true));
        assert_eq!(json["serial"], serde_json::json!("20e9318"));
        // Only a JSON `true` counts.
        std::fs::write(&path, r#"{"remember_pin":"yes","pin_rejected":1}"#).unwrap();
        let record = read_record(&state, "20e9318").unwrap();
        assert!(!record.remember_pin && !record.pin_rejected, "{record:?}");
        assert_eq!(files_in(&state.join("devices")), ["20e9318.json"]);
        let _ = std::fs::remove_dir_all(&state);
    }

    /// Decision 16's clear after an attempt needs the option still on.
    #[test]
    fn clear_pin_rejected_if_on_needs_remember_pin() {
        let state = scratch("ifon");
        assert!(set_remember_pin(&state, "s").unwrap());
        assert!(set_pin_rejected(&state, "s").unwrap());
        assert!(clear_pin_rejected_if_on(&state, "s").unwrap());
        let json = raw(&state, "s");
        assert!(json.get("pin_rejected").is_none(), "{json}");
        assert_eq!(json["remember_pin"], serde_json::json!(true), "{json}");

        assert!(forget_pin_record(&state, "s").unwrap());
        assert!(!clear_pin_rejected_if_on(&state, "s").unwrap());
        let json = raw(&state, "s");
        assert_eq!(json["pin_rejected"], serde_json::json!(true), "{json}");
        assert!(json.get("remember_pin").is_none(), "{json}");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn set_flags_create_a_record_that_is_not_set_up() {
        let state = scratch("create");
        assert_eq!(read_record(&state, "a"), None);
        assert!(set_off(&state, "a", true).unwrap());
        let record = read_record(&state, "a").unwrap();
        assert!(record.off && !record.companion && record.since.is_none());
        assert_eq!(raw(&state, "a")["serial"], serde_json::json!("a"));
        // Not set up yet: the first setup still reports (and notifies) once.
        assert!(record_setup(&state, "a", Install::Installed).unwrap());
        assert!(!record_setup(&state, "a", Install::Current).unwrap());
        let record = read_record(&state, "a").unwrap();
        assert!(record.companion && record.off && record.since.is_some());
        assert_eq!(files_in(&state.join("devices")), ["a.json"]);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn record_setup_after_undo_notifies_again() {
        let state = scratch("undo");
        let path = record_path(&state, "a");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"companion":false,"since":42,"name":"N","off":true,"serial":"a"}"#,
        )
        .unwrap();
        assert!(record_setup(&state, "a", Install::Installed).unwrap());
        let json = raw(&state, "a");
        assert_eq!(
            json,
            serde_json::json!({"companion": true, "since": 42, "name": "N", "off": true, "serial": "a"})
        );
        assert!(!record_setup(&state, "a", Install::Current).unwrap());
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn known_serials_reads_serial_key_and_stems() {
        let state = scratch("known");
        assert!(known_serials(&state).is_empty());
        let devices = state.join("devices");
        std::fs::create_dir_all(&devices).unwrap();
        std::fs::write(devices.join("_.._x.json"), r#"{"serial":"../x"}"#).unwrap();
        std::fs::write(devices.join("20e9318.json"), r#"{"companion":true}"#).unwrap();
        // Temp files and other files are not records.
        std::fs::write(devices.join(".20e9318.json.tmp-1"), "{}").unwrap();
        std::fs::write(devices.join("notes.txt"), "").unwrap();
        assert_eq!(known_serials(&state), ["../x", "20e9318"]);
        // A record written by set_off is known by its serial.
        set_off(&state, "192.168.1.5:5555", true).unwrap();
        assert_eq!(
            known_serials(&state),
            ["../x", "192.168.1.5:5555", "20e9318"]
        );
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn clean_name_trims_and_rejects_null() {
        assert_eq!(
            clean_name(" Xiaomi 11T Pro\n"),
            Some("Xiaomi 11T Pro".into())
        );
        assert_eq!(clean_name("null"), None);
        assert_eq!(clean_name(" null\r\n"), None);
        assert_eq!(clean_name(""), None);
        assert_eq!(clean_name(" \n"), None);
        assert_eq!(clean_name(&"x".repeat(100)), Some("x".repeat(64)));
        assert_eq!(clean_name("a\u{7}b"), Some("ab".into()));
        assert_eq!(clean_name(&"é".repeat(70)), Some("é".repeat(64)));
    }

    #[test]
    fn record_name_keeps_other_keys_and_needs_a_record() {
        let state = scratch("name");
        // No record: nothing is written, so the first-setup notice still fires later.
        assert!(!record_name(&state, "20e9318", "Xiaomi 11T Pro").unwrap());
        assert!(!record_path(&state, "20e9318").exists());
        assert_eq!(device_name(&state, "20e9318"), None);

        let path = record_path(&state, "20e9318");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"companion":true,"since":42,"extra":[1]}"#).unwrap();
        assert!(record_name(&state, "20e9318", "Xiaomi 11T Pro").unwrap());
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"companion": true, "since": 42, "extra": [1], "name": "Xiaomi 11T Pro", "serial": "20e9318"})
        );
        assert_eq!(
            device_name(&state, "20e9318"),
            Some("Xiaomi 11T Pro".into())
        );
        // The same name again changes nothing; a new one replaces it.
        assert!(!record_name(&state, "20e9318", "Xiaomi 11T Pro").unwrap());
        assert!(record_name(&state, "20e9318", "Work phone").unwrap());
        assert_eq!(device_name(&state, "20e9318"), Some("Work phone".into()));
        assert_eq!(
            names_in(state.clone())("20e9318"),
            Some("Work phone".into())
        );
        assert_eq!(names_in(state.clone())("other"), None);
        // No temp files are left behind.
        assert_eq!(files_in(&state.join("devices")), ["20e9318.json"]);
        // A record without a usable name has none.
        std::fs::write(&path, r#"{"companion":true,"name":""}"#).unwrap();
        assert_eq!(device_name(&state, "20e9318"), None);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn record_path_stays_inside_devices() {
        let state = Path::new("/s");
        assert_eq!(
            record_path(state, "20e9318"),
            Path::new("/s/devices/20e9318.json")
        );
        assert_eq!(
            record_path(state, "192.168.1.5:5555"),
            Path::new("/s/devices/192.168.1.5:5555.json")
        );
        assert_eq!(
            record_path(state, "../../x"),
            Path::new("/s/devices/_.._.._x.json")
        );
        assert_eq!(record_path(state, ""), Path::new("/s/devices/_.json"));
    }

    #[test]
    fn pm_path_prefers_the_base_apk() {
        assert_eq!(parse_pm_path(""), None);
        assert_eq!(
            parse_pm_path("package:/data/app/a/base.apk\r\n"),
            Some("/data/app/a/base.apk".into())
        );
        assert_eq!(
            parse_pm_path("package:/data/app/a/split_x.apk\npackage:/data/app/a/base.apk\n"),
            Some("/data/app/a/base.apk".into())
        );
        assert_eq!(parse_pm_path("error: device offline\n"), None);
    }

    #[test]
    fn setup_body_names_the_serial_and_the_undo_command() {
        assert_eq!(
            setup_body("20e9318", false),
            "Installed the Lantern companion app (keyboard and app list) on 20e9318. \
             Run `lantern undo-setup` to remove it."
        );
    }
}
