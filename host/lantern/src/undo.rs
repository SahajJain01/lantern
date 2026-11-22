//! `lantern undo-setup`: removes what Lantern put on a phone and what it recorded about it.
//!
//! Steps (one output line each; the run fails if any step fails, but every step runs):
//! 1. `helper --forget`: restores a journal a dead session left behind and deletes it and every
//!    Lantern file in `/data/local/tmp`. `--forget` deletes the jar it runs from, so the
//!    embedded jar is pushed first whenever it is missing.
//! 2. Notification access: when the record says Lantern granted it (`notif_access`) or the
//!    phone's `enabled_notification_listeners` lists the companion's listener (or that list
//!    can't be read), `cmd notification disallow_listener`, then read back until it is gone.
//!    Before the uninstall, so the access never outlives the companion unrecorded.
//! 3. `pm uninstall --user 0 dev.lantern.companion` (not installed is fine).
//! 4. The serial's menu entries, icons and folder (see [`remove_catalogue_entries`]).
//! 5. The saved PIN, when the record has `remember_pin` or `pin_rejected`: the record first
//!    drops `remember_pin` and gets `pin_rejected` (the owed delete), then the desktop's Secret
//!    Service deletes the phone's item; `pin_rejected` is cleared only once that is confirmed.
//!    A record with neither key never reaches the wallet (`saved PIN: none`); a record file
//!    that exists but cannot be read still tries the delete and prints its outcome.
//! 6. The device record is kept and switched off (`off:true, live:false`), so lanternd does
//!    not reconnect the phone by itself; `companion:false` too when the phone steps succeeded,
//!    so setting the phone up again says so, and `notif_access:false` after a confirmed
//!    removal.

use std::io::Write;
use std::path::Path;

use anyhow::{bail, Context, Result};
use futures_util::future::BoxFuture;

use crate::adb::{parse_device_list, Adb, ADB_CALL_TIMEOUT};
use crate::daemon::catalog::{self, Catalog, Dirs};
use crate::daemon::{companion, ipc, session};

/// Why undo-setup refuses while lanternd runs.
pub const STOP_FIRST: &str = "stop lanternd first (systemctl --user stop lanternd), or use \
     \"Remove Lantern from a phone…\" in Lantern's tray menu";

/// True if `error` (from [`ipc::query_status`]) means no lanternd is listening.
fn daemon_absent(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
            matches!(
                io.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            )
        })
    })
}

/// Fails with [`STOP_FIRST`] if lanternd answers on `sock` in any state: even idle it may be
/// waiting to retry a session, which would race the undo (reinstall the companion, write a
/// journal, have its helper killed).
pub fn check_daemon(sock: &Path) -> Result<()> {
    match ipc::query_status(sock) {
        Ok(_) => bail!(STOP_FIRST),
        Err(error) if daemon_absent(&error) => Ok(()),
        Err(error) => Err(error.context("could not ask lanternd whether a session is live")),
    }
}

/// The serial to undo: `--serial`, else `$LANTERN_SERIAL`, else the only device in
/// `adb devices` output.
pub fn resolve_serial(
    explicit: Option<&str>,
    env: Option<&str>,
    adb_devices: impl FnOnce() -> Result<String>,
) -> Result<String> {
    if let Some(serial) = explicit.or(env).filter(|s| !s.is_empty()) {
        return Ok(serial.to_owned());
    }
    let list = adb_devices()?;
    let online: Vec<String> = parse_device_list(&list)
        .into_iter()
        .filter(|entry| entry.state == "device")
        .map(|entry| entry.serial)
        .collect();
    match online.as_slice() {
        [only] => Ok(only.clone()),
        [] => bail!("no phone connected; pass --serial <serial>"),
        _ => bail!(
            "several phones connected ({}); pass --serial <serial>",
            online.join(", ")
        ),
    }
}

/// Removes `serial`'s menu entries, icons and folder (and the Phone submenu once no Lantern
/// entry is left), then rebuilds the KDE menu cache. Returns how many entries there were.
pub fn remove_catalogue_entries(serial: &str) -> Result<usize> {
    let dirs = Dirs::from_env()?;
    remove_catalogue_entries_with(dirs, serial, std::sync::Arc::new(catalog::run_kbuildsycoca))
}

/// [`remove_catalogue_entries`] under `dirs`, with `rebuild` instead of kbuildsycoca6.
pub fn remove_catalogue_entries_with(
    dirs: Dirs,
    serial: &str,
    rebuild: catalog::Rebuild,
) -> Result<usize> {
    // The other phones' folders keep their names from the device records.
    let names = companion::names_in(dirs.state.clone());
    let mut catalog = Catalog::with_rebuild(dirs, rebuild);
    catalog.set_names(names);
    // Dropping the catalogue runs its pending rebuild before returning.
    catalog.remove_serial(serial)
}

async fn forget(adb: &Adb) -> Result<String> {
    // A previous session's helper or its Cleanup may still be restoring the phone.
    session::wait_for_previous_helpers(adb, session::PREVIOUS_HELPER_WAIT).await?;
    let (_, remote) = session::deploy_helper(adb)
        .await
        .context("push the helper jar")?;
    let cmd = format!("CLASSPATH={remote} app_process / dev.lantern.helper.Main --forget");
    let out = adb.shell_output(&[&cmd], ADB_CALL_TIMEOUT).await?;
    let text = out.text.trim();
    if !out.success {
        bail!(
            "{}",
            if text.is_empty() {
                "--forget failed"
            } else {
                text
            }
        );
    }
    Ok(text
        .lines()
        .rev()
        .find(|line| line.starts_with("forgot "))
        .unwrap_or(text)
        .to_owned())
}

/// Step 2: `Ok(true)` when access was removed (confirmed), `Ok(false)` when it was never
/// granted (not recorded, and a successful read shows it absent), `Err` (first line) when the
/// removal failed or could not be confirmed.
async fn remove_notif_access(adb: &Adb, state_dir: &Path) -> Result<bool, String> {
    let recorded = companion::read_record(state_dir, adb.serial()).is_some_and(|r| r.notif_access);
    // An unreadable list may still hold it: try, and report what the read-back shows.
    let listed = companion::read_listener_listed(adb).await != Some(false);
    if !recorded && !listed {
        return Ok(false);
    }
    companion::revoke_access(adb).await.map(|()| true)
}

async fn remove_companion(adb: &Adb) -> Result<&'static str> {
    if companion::installed_path(adb).await?.is_none() {
        return Ok("not installed");
    }
    companion::uninstall(adb).await?;
    Ok("uninstalled")
}

fn first_line(error: &anyhow::Error) -> String {
    format!("{error:#}").replace('\n', " ")
}

/// Runs undo-setup for `adb`'s serial, printing one line per step to `out`. `Err` means it
/// refused (lanternd running) or could not check; otherwise `Ok(all steps ok)`.
pub async fn run(
    adb: &Adb,
    sock: &Path,
    state_dir: &Path,
    out: &mut (dyn Write + Send),
) -> Result<bool> {
    check_daemon(sock)?;
    run_steps(
        adb,
        state_dir,
        &remove_catalogue_entries,
        &|serial| Box::pin(crate::secrets::forget_saved(serial)),
        out,
    )
    .await
}

/// Step 5: the saved PIN: its output line and whether the step succeeded.
async fn forget_saved_pin(
    state_dir: &Path,
    serial: &str,
    forget_pin: &(dyn Fn(String) -> BoxFuture<'static, Result<usize, String>> + Sync),
) -> (String, bool) {
    let record = companion::read_record(state_dir, serial);
    // Rule (q): a record file that exists (or may) but cannot be read could hide a saved PIN,
    // so the delete is still tried; nothing can go on record in such a file.
    let unreadable = record.is_none()
        && !matches!(
            companion::record_path(state_dir, serial).try_exists(),
            Ok(false)
        );
    let keys = record.is_some_and(|record| record.remember_pin || record.pin_rejected);
    if !keys && !unreadable {
        return ("saved PIN: none".to_owned(), true);
    }
    // The owed delete goes on record first, so a failed or cut-off delete is retried.
    if !unreadable {
        if let Err(error) = companion::forget_pin_record(state_dir, serial) {
            return (format!("saved PIN: FAILED: {}", first_line(&error)), false);
        }
    }
    match forget_pin(serial.to_owned()).await {
        Ok(_) if unreadable => ("saved PIN: forgotten".to_owned(), true),
        Ok(_) => {
            if let Err(error) = companion::clear_pin_rejected(state_dir, serial, true) {
                tracing::warn!(
                    serial,
                    error = format!("{error:#}"),
                    "saved PIN forgotten; pin_rejected not cleared"
                );
            }
            ("saved PIN: forgotten".to_owned(), true)
        }
        Err(why) => (
            format!("saved PIN: FAILED: {}", why.replace('\n', " ")),
            false,
        ),
    }
}

/// Steps 1–6 for `adb`'s serial, one line each to `out` (see the module doc); `remove_entries`
/// removes the serial's menu entries and `forget_pin` deletes its saved PIN in the Secret
/// Service (`Ok(items deleted)`, else the failure's text). lanternd runs this itself (tray
/// "Remove Lantern from a phone…") once its session on the phone is closed. `Err` only if
/// writing to `out` fails; otherwise `Ok(all steps ok)`. (`Sync`/`Send` so lanternd can run it
/// on its multi-threaded runtime.)
pub async fn run_steps(
    adb: &Adb,
    state_dir: &Path,
    remove_entries: &(dyn Fn(&str) -> Result<usize> + Sync),
    forget_pin: &(dyn Fn(String) -> BoxFuture<'static, Result<usize, String>> + Sync),
    out: &mut (dyn Write + Send),
) -> Result<bool> {
    let serial = adb.serial().to_owned();
    let mut phone_ok = true;

    match forget(adb).await {
        Ok(result) => writeln!(out, "helper --forget: {result}")?,
        Err(error) => {
            phone_ok = false;
            writeln!(out, "helper --forget: FAILED: {}", first_line(&error))?;
        }
    }
    let mut access_removed = false;
    match remove_notif_access(adb, state_dir).await {
        Ok(true) => {
            access_removed = true;
            writeln!(out, "notifications: access removed")?
        }
        Ok(false) => writeln!(out, "notifications: not granted")?,
        Err(error) => {
            phone_ok = false;
            writeln!(out, "notifications: FAILED: {}", error.replace('\n', " "))?;
        }
    }
    match remove_companion(adb).await {
        Ok(result) => writeln!(out, "companion: {result}")?,
        Err(error) => {
            phone_ok = false;
            writeln!(out, "companion: FAILED: {}", first_line(&error))?;
        }
    }
    let mut ok = phone_ok;
    match remove_entries(&serial) {
        Ok(n) => writeln!(out, "catalogue: removed {n} entries")?,
        Err(error) => {
            ok = false;
            writeln!(out, "catalogue: FAILED: {}", first_line(&error))?;
        }
    }
    // Not a phone step: a failed wallet delete fails the run but not `companion: false`.
    let (line, pin_ok) = forget_saved_pin(state_dir, &serial, forget_pin).await;
    ok &= pin_ok;
    writeln!(out, "{line}")?;
    let record = companion::update_record(state_dir, &serial, |map| {
        map.insert("off".to_owned(), true.into());
        map.insert("live".to_owned(), false.into());
        if phone_ok {
            map.insert("companion".to_owned(), false.into());
        }
        if access_removed {
            map.insert("notif_access".to_owned(), false.into());
        }
    });
    match record {
        Ok(_) if phone_ok => writeln!(out, "device record: kept, switched off")?,
        Ok(_) => writeln!(
            out,
            "device record: kept, switched off (phone steps failed)"
        )?,
        Err(error) => {
            ok = false;
            writeln!(out, "device record: FAILED: {}", first_line(&error))?;
        }
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_entries_of_the_serial_are_removed() {
        use crate::daemon::catalog::{AppEntry, Catalog, Dirs};
        let root = std::env::temp_dir().join(format!("lantern-undo-cat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dirs = Dirs {
            applications: root.join("applications"),
            icons: root.join("icons"),
            menus: root.join("menus"),
            directories: root.join("directories"),
            state: root.join("state"),
            exe: "/usr/bin/lantern".into(),
        };
        let mut cat = Catalog::with_rebuild(dirs.clone(), std::sync::Arc::new(|| {}));
        for (serial, pkg) in [
            ("mine", "com.a"),
            ("mine", "com.s"),
            ("other", "com.s"),
            ("other", "com.c"),
        ] {
            cat.start_session(serial);
            cat.upsert(
                serial,
                &AppEntry {
                    pkg: pkg.into(),
                    user: 0,
                    label: pkg.into(),
                    work: false,
                    icon_png: Vec::new(),
                },
            )
            .unwrap();
        }
        drop(cat);
        let removed =
            remove_catalogue_entries_with(dirs.clone(), "mine", std::sync::Arc::new(|| {}));
        let mut left: Vec<String> = std::fs::read_dir(&dirs.applications)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        let shared =
            Catalog::with_rebuild(dirs.clone(), std::sync::Arc::new(|| {})).phones("com.s", 0);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(removed.unwrap(), 2);
        // "mine" synced first, so it kept the legacy names; the other phone's files stay.
        assert_eq!(
            left,
            [
                "lantern.com.c-pother.desktop",
                "lantern.com.s-pother.desktop"
            ]
        );
        assert_eq!(shared, ["other"]);
    }

    #[test]
    fn stop_first_points_at_the_tray() {
        assert_eq!(
            STOP_FIRST,
            "stop lanternd first (systemctl --user stop lanternd), or use \"Remove Lantern from a phone…\" in Lantern's tray menu"
        );
    }

    #[test]
    fn no_daemon_does_not_block() {
        let dir = std::env::temp_dir().join(format!("lantern-undo-{}", std::process::id()));
        check_daemon(&dir.join("absent.sock")).unwrap();
    }

    #[test]
    fn serial_comes_from_flag_env_or_the_only_device() {
        let never = || -> Result<String> { panic!("adb devices not needed") };
        assert_eq!(resolve_serial(Some("x"), Some("y"), never).unwrap(), "x");
        assert_eq!(resolve_serial(None, Some("y"), never).unwrap(), "y");
        let one = || Ok("List of devices attached\n20e9318\tdevice\nzz\toffline\n\n".to_owned());
        assert_eq!(resolve_serial(None, None, one).unwrap(), "20e9318");
        let none = || Ok("List of devices attached\n\n".to_owned());
        assert!(resolve_serial(None, None, none).is_err());
        let two = || Ok("List of devices attached\na\tdevice\nb\tdevice\n".to_owned());
        let error = resolve_serial(None, None, two).unwrap_err().to_string();
        assert!(error.contains("--serial"), "{error}");
    }
}
