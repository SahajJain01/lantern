use super::*;

/// An `Env` from plain strings (`None` = unset).
fn e(exec_pid: Option<&str>, pid: u32, socket: Option<&str>, port: Option<&str>) -> Env {
    Env {
        exec_pid: exec_pid.map(OsString::from),
        pid,
        server_socket: socket.map(OsString::from),
        server_port: port.map(OsString::from),
    }
}

#[test]
fn managed_only_as_the_units_main_process() {
    assert_eq!(
        decide(&e(Some("4242"), 4242, None, None)),
        Policy::Managed { port: 5037 }
    );
    // A child of the unit's main process, or a test.
    assert_eq!(
        decide(&e(Some("4242"), 4243, None, None)),
        Policy::Unmanaged
    );
    // Run by hand.
    assert_eq!(decide(&e(None, 4242, None, None)), Policy::Unmanaged);
    assert_eq!(decide(&e(Some("abc"), 4242, None, None)), Policy::Unmanaged);
    assert_eq!(decide(&e(Some(""), 4242, None, None)), Policy::Unmanaged);
}

#[test]
fn a_bad_or_missing_port_is_5037() {
    assert_eq!(
        decide(&e(Some("7"), 7, None, Some("5038"))),
        Policy::Managed { port: 5038 }
    );
    for bad in ["0", "70000", "x", ""] {
        assert_eq!(
            decide(&e(Some("7"), 7, None, Some(bad))),
            Policy::Managed { port: 5037 },
            "{bad:?}"
        );
    }
}

#[test]
fn his_own_server_socket_is_left_alone() {
    assert_eq!(
        decide(&e(Some("7"), 7, Some("tcp:localhost:5037"), None)),
        Policy::Unmanaged
    );
}

#[test]
fn client_socket_is_the_loopback_address() {
    assert_eq!(
        client_socket(Policy::Managed { port: 5038 }).as_deref(),
        Some("tcp:127.0.0.1:5038")
    );
    assert_eq!(client_socket(Policy::Unmanaged), None);
}

#[test]
fn scope_argv_is_exact() {
    let argv: Vec<String> = scope_argv(OsStr::new("/x/adb"), 5038)
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        argv,
        [
            "systemd-run",
            "--user",
            "--scope",
            "--quiet",
            "--collect",
            "--description=adb server (started by Lantern)",
            "--",
            "/x/adb",
            "-P",
            "5038",
            "start-server"
        ]
    );
}
