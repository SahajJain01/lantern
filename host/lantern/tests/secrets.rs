//! The Secret Service client (`lantern::secrets`) against the fake `org.freedesktop.secrets`
//! on a private bus (never the real session bus or KDE Wallet).

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{attrs, Bus, FakeItem, FakeSecrets, SecretCall, SEARCH_AS};
use lantern::secrets::{Found, Wallet, WalletError};
use lantern::unlock::Pin;

fn wallet(bus: &Bus) -> Wallet {
    Wallet::at(&bus.address).with_limits(Duration::from_millis(300), Duration::from_millis(600))
}

fn pin(digits: &str) -> Pin {
    Pin::parse(digits.to_owned()).unwrap()
}

fn state(fake: FakeSecrets) -> Arc<Mutex<FakeSecrets>> {
    Arc::new(Mutex::new(fake))
}

fn calls(state: &Arc<Mutex<FakeSecrets>>) -> Vec<SecretCall> {
    state.lock().unwrap().calls.clone()
}

fn no_unlock_no_prompt(calls: &[SecretCall]) {
    assert!(!calls.contains(&SecretCall::Unlock), "{calls:?}");
    assert!(!calls.contains(&SecretCall::Prompt), "{calls:?}");
}

fn gets(calls: &[SecretCall]) -> usize {
    calls
        .iter()
        .filter(|c| matches!(c, SecretCall::GetSecret(_)))
        .count()
}

fn creates(calls: &[SecretCall]) -> usize {
    calls
        .iter()
        .filter(|c| matches!(c, SecretCall::Create { .. }))
        .count()
}

fn found_pin(found: Found) -> Pin {
    match found {
        Found::Pin(pin) => pin,
        other => panic!("expected a PIN, got {other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn found_returns_the_pin_through_a_plain_session() {
    let bus = Bus::start();
    let fake = state(FakeSecrets {
        items: vec![FakeItem::lantern("s1", b"2468")],
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    let got = found_pin(wallet(&bus).find("s1").await.unwrap());
    assert!(got == pin("2468"), "the saved digits");
    assert_eq!(
        calls(&fake),
        vec![
            SecretCall::ReadAlias("default".into()),
            SecretCall::OpenSession("plain".into()),
            SecretCall::Search(attrs("s1")),
            SecretCall::GetSecret(0),
            SecretCall::CloseSession,
        ]
    );
}

/// Task 1 review M3: `OpenSession`'s input is the string variant `""`.
#[tokio::test(flavor = "current_thread")]
async fn open_session_input_is_an_empty_string_variant() {
    let bus = Bus::start();
    let fake = state(FakeSecrets {
        items: vec![FakeItem::lantern("s1", b"2468")],
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    found_pin(wallet(&bus).find("s1").await.unwrap());
    assert_eq!(fake.lock().unwrap().session_inputs, ["s:"]);
}

/// Task 1 review M3: a locked item among the search results stops a save (before any
/// `CreateItem`, so no secret is sent) and a forget, with `Locked`, running no prompt; the
/// unlocked match is still deleted.
#[tokio::test(flavor = "current_thread")]
async fn save_and_forget_with_a_locked_match_are_locked() {
    for save in [true, false] {
        let bus = Bus::start();
        let mut locked = FakeItem::lantern("s1", b"1111");
        locked.label = "a locked copy".into();
        locked.locked = true;
        let fake = state(FakeSecrets {
            items: vec![FakeItem::lantern("s1", b"2468"), locked],
            ..Default::default()
        });
        let _server = bus.serve_secrets(fake.clone()).await;
        let w = wallet(&bus);
        let error = if save {
            w.save("s1", "Lantern PIN for Test Phone", &pin("1357"))
                .await
                .unwrap_err()
        } else {
            w.forget("s1").await.unwrap_err()
        };
        assert_eq!(error, WalletError::Locked, "save={save}");
        let calls = calls(&fake);
        no_unlock_no_prompt(&calls);
        assert_eq!(creates(&calls), 0, "save={save}: no secret sent");
        assert_eq!(gets(&calls), 0, "save={save}");
        let state = fake.lock().unwrap();
        assert_eq!(
            state.items.len(),
            1,
            "save={save}: only the locked one is left"
        );
        assert!(state.items[0].locked);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn locked_collection_is_never_searched() {
    let bus = Bus::start();
    let fake = state(FakeSecrets {
        items: vec![FakeItem::lantern("s1", b"2468")],
        collection_locked: true,
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    let w = wallet(&bus);
    assert_eq!(w.find("s1").await.unwrap_err(), WalletError::Locked);
    assert_eq!(
        w.save("s1", "Lantern PIN for Test Phone", &pin("1357"))
            .await
            .unwrap_err(),
        WalletError::Locked
    );
    assert_eq!(w.forget("s1").await.unwrap_err(), WalletError::Locked);
    assert_eq!(
        calls(&fake),
        vec![SecretCall::ReadAlias("default".into()); 3],
        "no session, search, secret, unlock or prompt"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn absent_when_no_item() {
    let bus = Bus::start();
    let fake = state(FakeSecrets {
        items: vec![FakeItem::lantern("s2", b"2468")],
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    assert!(matches!(
        wallet(&bus).find("s1").await.unwrap(),
        Found::Absent
    ));
    assert_eq!(gets(&calls(&fake)), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn two_items_are_ambiguous_and_none_is_read() {
    let bus = Bus::start();
    let mut second = FakeItem::lantern("s1", b"1357");
    second.label = "another tool's copy".into();
    let fake = state(FakeSecrets {
        items: vec![FakeItem::lantern("s1", b"2468"), second],
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    assert!(matches!(
        wallet(&bus).find("s1").await.unwrap(),
        Found::Ambiguous(2)
    ));
    assert_eq!(gets(&calls(&fake)), 0, "no GetSecret");
}

#[tokio::test(flavor = "current_thread")]
async fn item_with_other_serial_attribute_is_not_used() {
    let bus = Bus::start();
    let mut item = FakeItem::lantern("s2", b"2468");
    // The fake's search returns it for `serial = s1`; its Attributes say `serial = s2`.
    item.attrs
        .insert(format!("{SEARCH_AS}serial"), "s1".to_owned());
    let fake = state(FakeSecrets {
        items: vec![item],
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    assert!(matches!(
        wallet(&bus).find("s1").await.unwrap(),
        Found::Absent
    ));
    let calls = calls(&fake);
    assert!(
        calls.contains(&SecretCall::Search(attrs("s1"))),
        "{calls:?}"
    );
    assert_eq!(gets(&calls), 0, "no GetSecret");
}

#[tokio::test(flavor = "current_thread")]
async fn locked_item_is_unavailable_and_nothing_is_unlocked() {
    let bus = Bus::start();
    let mut item = FakeItem::lantern("s1", b"2468");
    item.locked = true;
    let fake = state(FakeSecrets {
        items: vec![item],
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    assert_eq!(
        wallet(&bus).find("s1").await.unwrap_err(),
        WalletError::Locked
    );
    let calls = calls(&fake);
    no_unlock_no_prompt(&calls);
    assert_eq!(gets(&calls), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn invalid_value_is_deleted_and_absent() {
    let bus = Bus::start();
    let fake = state(FakeSecrets {
        items: vec![FakeItem::lantern("s1", b"12a4")],
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    assert!(matches!(
        wallet(&bus).find("s1").await.unwrap(),
        Found::Absent
    ));
    let state = fake.lock().unwrap();
    assert!(
        state.calls.contains(&SecretCall::Delete(0)),
        "{:?}",
        state.calls
    );
    assert!(state.items.is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn save_creates_one_item_with_label_attrs_and_replace() {
    let bus = Bus::start();
    let fake = state(FakeSecrets {
        items: vec![FakeItem::lantern("s2", b"9999")],
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    let w = wallet(&bus);
    w.save("s1", "Lantern PIN for Test Phone", &pin("1357"))
        .await
        .unwrap();
    let create = SecretCall::Create {
        label: "Lantern PIN for Test Phone".into(),
        attrs: attrs("s1"),
        replace: true,
        content_type: "text/plain".into(),
    };
    {
        let state = fake.lock().unwrap();
        assert_eq!(state.calls[0], SecretCall::ReadAlias("default".into()));
        assert!(state.calls.contains(&create), "{:?}", state.calls);
        let saved: Vec<_> = state
            .items
            .iter()
            .filter(|i| i.attrs == attrs("s1"))
            .collect();
        assert_eq!(saved.len(), 1);
        assert!(saved[0].value == b"1357", "the stored value");
        assert_eq!(saved[0].label, "Lantern PIN for Test Phone");
        assert_eq!(state.items.len(), 2, "the other phone's item is kept");
    }

    // An existing match is deleted first, then created again.
    fake.lock().unwrap().calls.clear();
    w.save("s1", "Lantern PIN for Test Phone", &pin("2468"))
        .await
        .unwrap();
    let state = fake.lock().unwrap();
    let delete = state
        .calls
        .iter()
        .position(|c| matches!(c, SecretCall::Delete(_)))
        .expect("the old item deleted");
    let created = state.calls.iter().position(|c| *c == create).unwrap();
    assert!(delete < created, "{:?}", state.calls);
    let saved: Vec<_> = state
        .items
        .iter()
        .filter(|i| i.attrs == attrs("s1"))
        .collect();
    assert_eq!(saved.len(), 1);
    assert!(saved[0].value == b"2468", "the new value");
}

#[tokio::test(flavor = "current_thread")]
async fn save_into_locked_collection_fails_and_runs_no_prompt() {
    let bus = Bus::start();
    let fake = state(FakeSecrets {
        collection_locked: true,
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    assert_eq!(
        wallet(&bus)
            .save("s1", "Lantern PIN for Test Phone", &pin("1357"))
            .await
            .unwrap_err(),
        WalletError::Locked
    );
    let calls = calls(&fake);
    assert_eq!(creates(&calls), 0, "no Create");
    no_unlock_no_prompt(&calls);
}

#[tokio::test(flavor = "current_thread")]
async fn save_needing_a_prompt_fails_and_runs_no_prompt() {
    let bus = Bus::start();
    let fake = state(FakeSecrets {
        prompt_on_create: true,
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    assert_eq!(
        wallet(&bus)
            .save("s1", "Lantern PIN for Test Phone", &pin("1357"))
            .await
            .unwrap_err(),
        WalletError::PromptNeeded
    );
    let calls = calls(&fake);
    assert_eq!(creates(&calls), 1);
    no_unlock_no_prompt(&calls);
    assert!(fake.lock().unwrap().items.is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn forget_deletes_every_match() {
    let bus = Bus::start();
    let mut second = FakeItem::lantern("s1", b"1357");
    second.label = "another tool's copy".into();
    let fake = state(FakeSecrets {
        items: vec![
            FakeItem::lantern("s1", b"2468"),
            FakeItem::lantern("s2", b"9999"),
            second,
        ],
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    assert_eq!(wallet(&bus).forget("s1").await.unwrap(), 2);
    let state = fake.lock().unwrap();
    assert_eq!(state.items.len(), 1);
    assert_eq!(state.items[0].attrs, attrs("s2"));
    assert!(!state
        .calls
        .contains(&SecretCall::OpenSession("plain".into())));
}

#[tokio::test(flavor = "current_thread")]
async fn forget_needing_a_prompt_fails() {
    let bus = Bus::start();
    let fake = state(FakeSecrets {
        items: vec![FakeItem::lantern("s1", b"2468")],
        prompt_on_delete: true,
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    assert_eq!(
        wallet(&bus).forget("s1").await.unwrap_err(),
        WalletError::PromptNeeded
    );
    let calls = calls(&fake);
    assert!(calls.contains(&SecretCall::Delete(0)), "{calls:?}");
    no_unlock_no_prompt(&calls);
}

#[tokio::test(flavor = "current_thread")]
async fn forget_with_nothing_saved_is_ok_0() {
    let bus = Bus::start();
    let fake = state(FakeSecrets::default());
    let _server = bus.serve_secrets(fake.clone()).await;
    assert_eq!(wallet(&bus).forget("s1").await.unwrap(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn slow_service_times_out_within_the_limit() {
    let bus = Bus::start();
    let fake = state(FakeSecrets {
        items: vec![FakeItem::lantern("s1", b"2468")],
        delay: Some(Duration::from_secs(2)),
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    let started = Instant::now();
    assert_eq!(
        wallet(&bus).find("s1").await.unwrap_err(),
        WalletError::Timeout
    );
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn no_service_is_unavailable() {
    let bus = Bus::start();
    let w = wallet(&bus);
    let started = Instant::now();
    assert_eq!(w.find("s1").await.unwrap_err(), WalletError::NoService);
    assert_eq!(
        w.save("s1", "Lantern PIN for Test Phone", &pin("1357"))
            .await
            .unwrap_err(),
        WalletError::NoService
    );
    assert_eq!(w.forget("s1").await.unwrap_err(), WalletError::NoService);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn errors_and_logs_carry_no_pin() {
    const PIN: &str = "86420975";
    let capture = common::capture::start();
    let mut seen = Vec::new();
    let item = || FakeItem::lantern("s1", PIN.as_bytes());

    let cases: Vec<FakeSecrets> = vec![
        // Success.
        FakeSecrets {
            items: vec![item()],
            ..Default::default()
        },
        FakeSecrets {
            items: vec![item()],
            collection_locked: true,
            ..Default::default()
        },
        FakeSecrets {
            items: vec![FakeItem {
                locked: true,
                ..item()
            }],
            ..Default::default()
        },
        FakeSecrets {
            items: vec![item()],
            prompt_on_create: true,
            prompt_on_delete: true,
            ..Default::default()
        },
        FakeSecrets {
            items: vec![item()],
            delay: Some(Duration::from_secs(2)),
            ..Default::default()
        },
        // Not a PIN (deleted as invalid), still carrying the digits.
        FakeSecrets {
            items: vec![FakeItem::lantern("s1", b"86420975x")],
            ..Default::default()
        },
        FakeSecrets {
            items: vec![item(), item()],
            ..Default::default()
        },
    ];
    for fake in cases {
        let bus = Bus::start();
        let fake = state(fake);
        let _server = bus.serve_secrets(fake.clone()).await;
        let w = wallet(&bus);
        match w.find("s1").await {
            Ok(found) => seen.push(format!("{found:?}")),
            Err(e) => seen.push(format!("{e:?} {e}")),
        }
        if let Err(e) = w.save("s1", "Lantern PIN for Test Phone", &pin(PIN)).await {
            seen.push(format!("{e:?} {e}"));
        }
        match w.forget("s1").await {
            Ok(n) => seen.push(n.to_string()),
            Err(e) => seen.push(format!("{e:?} {e}")),
        }
    }
    // No service at all.
    let bus = Bus::start();
    let w = wallet(&bus);
    for e in [
        w.find("s1").await.unwrap_err(),
        w.save("s1", "Lantern PIN for Test Phone", &pin(PIN))
            .await
            .unwrap_err(),
        w.forget("s1").await.unwrap_err(),
    ] {
        seen.push(format!("{e:?} {e}"));
    }
    // Bus GUIDs as zbus traces them in each handshake (`Reading OK <32 hex digits>`, random per
    // private bus) that hold PIN digits by chance ("8642": about 0.35% of runs with 8 buses),
    // and a scratch path (its pid).
    for guid in [
        "0123456789abcdef8642fedcba987654",
        "0123456789abcdef864209fedcba9876",
    ] {
        tracing::trace!(target: "zbus::connection::handshake::common", "Reading OK {guid}");
    }
    let scratch = std::env::temp_dir().join(format!("lantern-bus-{}-0", std::process::id()));
    tracing::trace!("listening on unix:dir={}", scratch.display());
    // Each line without its timestamp (whose microseconds can spell any four digits); only a
    // token shaped like one is removed, so a line starting with the PIN is still caught.
    assert_eq!(
        common::capture::strip_timestamp("86420975 a continuation line"),
        "86420975 a continuation line"
    );
    assert_eq!(
        common::capture::strip_timestamp("2026-11-23T10:00:00.864209Z  INFO x"),
        " INFO x"
    );
    // Bus GUIDs and the pid masked (their random digits spell anything); a PIN in a line
    // around them is still seen.
    assert_eq!(
        common::capture::mask_bus_noise(
            "Reading OK 0123456789abcdef8642fedcba987654\nguid=0123456789abcdef8642fedcba987654,x"
        ),
        "Reading OK <guid>\nguid=<guid>,x"
    );
    assert_eq!(
        common::capture::mask_bus_noise("pin 86420975 beside 0123456789abcdef0123456789abcdef"),
        "pin 86420975 beside <guid>"
    );
    let text = common::capture::mask_bus_noise(&capture.log.without_timestamps());
    assert!(
        text.contains("Reading OK <guid>") && text.contains("lantern-bus-<pid>-"),
        "the crafted GUID and scratch path lines were captured and masked"
    );
    assert!(
        text.contains("zbus"),
        "the capture saw zbus's own trace lines"
    );
    assert!(
        text.contains("wallet item is not a PIN; deleting it"),
        "the capture saw the client's own lines"
    );
    let seen = seen.join("\n");
    // The PIN, a 6-digit fragment of it and its bytes as a Debug list (`ay`); a 4-digit
    // fragment matched other random numbers by chance.
    for needle in [PIN, "864209", "56, 54, 52, 50, 48, 57"] {
        assert!(!text.contains(needle), "the log carries {needle:?}");
        assert!(
            !seen.contains(needle),
            "an error or Debug carries {needle:?}"
        );
    }
    assert!(seen.contains("Pin(<redacted>)"), "the success case ran");
    assert!(seen.contains("wallet locked"), "the failure cases ran");
}

/// Item 6 (DAY-1, rule (p)): a second, locked wallet holds a matching item that the
/// service-wide search would return. `find`, `save` and `forget` on the open default still
/// work, and nothing touches the second wallet or searches all collections.
#[tokio::test(flavor = "current_thread")]
async fn only_the_default_wallet_is_searched() {
    let bus = Bus::start();
    let fake = state(FakeSecrets {
        items: vec![FakeItem::lantern("s1", b"2468")],
        other_items: vec![FakeItem::lantern("s1", b"1111")],
        other_locked: true,
        ..Default::default()
    });
    let _server = bus.serve_secrets(fake.clone()).await;
    let w = wallet(&bus);
    let got = found_pin(w.find("s1").await.unwrap());
    assert!(got == pin("2468"), "the default wallet's digits");
    w.save("s1", "Lantern PIN for Test Phone", &pin("1357"))
        .await
        .unwrap();
    {
        let state = fake.lock().unwrap();
        assert_eq!(state.items.len(), 1);
        assert!(
            state.items[0].value == b"1357",
            "replaced in the default wallet"
        );
    }
    assert_eq!(w.forget("s1").await.unwrap(), 1);
    assert!(fake.lock().unwrap().items.is_empty());
    let calls = calls(&fake);
    assert!(
        !calls
            .iter()
            .any(|c| matches!(c, SecretCall::ServiceSearch(_) | SecretCall::OtherWallet(_))),
        "{calls:?}"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|c| matches!(c, SecretCall::Search(_)))
            .count(),
        3,
        "{calls:?}"
    );
    no_unlock_no_prompt(&calls);
}
