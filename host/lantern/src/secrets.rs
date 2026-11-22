//! The saved phone PIN in the desktop Secret Service (`org.freedesktop.secrets`; KDE Wallet's
//! `ksecretd` on Sahaj's PC).
//!
//! One item per phone in the `default` collection, keyed by the attributes `application =
//! lantern` and `serial = <serial>`. Every operation opens its own bus connection (never the
//! prompt's notification connection) and reads the collection's `Locked` property before
//! anything else: a locked wallet means "unavailable this time", and no code path here calls
//! `Unlock` or runs a `Prompt`. Items are searched in that collection only (its own
//! `SearchItems`), and every call is sent with the no-auto-start flag, so Lantern never starts
//! a secret service (design A20). Every call is bounded by [`CALL_LIMIT`], every operation by
//! [`OP_LIMIT`]. The secret travels in a `plain` session (the bus is local; the encrypted
//! session would need crypto crates Lantern doesn't have) that dies with the connection.
//!
//! A `zbus::Error` is never logged, formatted or `Debug`-printed (a method error carries the
//! service's text and its reply); it is mapped to a [`WalletError`] first, which holds at most
//! a D-Bus error name.

use std::collections::HashMap;
use std::future::Future;
use std::time::Duration;

use futures_util::StreamExt;
use zbus::message::{Flags, Message, Type as MessageType};
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Type, Value};
use zbus::{Connection, DBusError, MessageStream};

use crate::unlock::Pin;

/// The `application` attribute of every Lantern item.
pub const APPLICATION: &str = "lantern";
/// The longest a single Secret Service call may take.
pub const CALL_LIMIT: Duration = Duration::from_secs(5);
/// The longest a whole wallet operation (`find`, `save`, `forget`) may take.
pub const OP_LIMIT: Duration = Duration::from_secs(10);

const SERVICE: &str = "org.freedesktop.secrets";
const SERVICE_PATH: &str = "/org/freedesktop/secrets";
const SERVICE_IFACE: &str = "org.freedesktop.Secret.Service";
const COLLECTION_IFACE: &str = "org.freedesktop.Secret.Collection";
const ITEM_IFACE: &str = "org.freedesktop.Secret.Item";
const SESSION_IFACE: &str = "org.freedesktop.Secret.Session";
const PROPERTIES_IFACE: &str = "org.freedesktop.DBus.Properties";
const LABEL: &str = "org.freedesktop.Secret.Item.Label";
const ATTRIBUTES: &str = "org.freedesktop.Secret.Item.Attributes";
const NO_SERVICE: [&str; 2] = [
    "org.freedesktop.DBus.Error.ServiceUnknown",
    "org.freedesktop.DBus.Error.NameHasNoOwner",
];

/// Why a phone can't have its PIN saved (Decision 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotAllowed {
    /// A wireless adb serial (`ip:port`, mDNS `._adb-tls-`): not one physical phone.
    Wireless,
    /// A serial many devices share, so it can't name one phone.
    Generic,
}

impl NotAllowed {
    pub fn reason(self) -> &'static str {
        match self {
            NotAllowed::Wireless => "wireless connection",
            NotAllowed::Generic => "generic serial",
        }
    }
}

const GENERIC_SERIALS: [&str; 5] = [
    "0123456789ABCDEF",
    "0123456789",
    "0000000000000000",
    "1234567890ABCDEF",
    "unknown",
];

/// Whether `serial` may have a saved PIN.
pub fn pin_allowed(serial: &str) -> Result<(), NotAllowed> {
    if serial.contains(':') || serial.contains("._adb-tls-") {
        return Err(NotAllowed::Wireless);
    }
    if serial.is_empty()
        || serial.starts_with("emulator-")
        || GENERIC_SERIALS
            .iter()
            .any(|generic| serial.eq_ignore_ascii_case(generic))
    {
        return Err(NotAllowed::Generic);
    }
    Ok(())
}

/// What [`Wallet::find`] found for a phone.
#[derive(Debug)]
pub enum Found {
    /// Exactly one item, naming this phone, holding a valid PIN.
    Pin(Pin),
    Absent,
    /// More than one item for this phone: none is used.
    Ambiguous(usize),
}

/// Why a wallet operation did nothing (or not all of it). Holds no message text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalletError {
    NoService,
    Locked,
    PromptNeeded,
    Timeout,
    /// A D-Bus error name, or `io` for anything that isn't a method error.
    Bus(String),
}

impl std::fmt::Display for WalletError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WalletError::NoService => f.write_str("no secret service"),
            WalletError::Locked => f.write_str("wallet locked"),
            WalletError::PromptNeeded => f.write_str("a wallet prompt is needed"),
            WalletError::Timeout => f.write_str("timed out"),
            WalletError::Bus(name) => write!(f, "bus error {name}"),
        }
    }
}

impl std::error::Error for WalletError {}

/// Maps a zbus error to a [`WalletError`] without looking at any message text.
fn wallet_error(error: zbus::Error) -> WalletError {
    let name = match &error {
        zbus::Error::MethodError(name, _, _) => Some(name.as_str().to_owned()),
        zbus::Error::FDO(fdo) => Some(fdo.name().as_str().to_owned()),
        _ => None,
    };
    match name {
        Some(name) if NO_SERVICE.contains(&name.as_str()) => WalletError::NoService,
        Some(name) => WalletError::Bus(name),
        None => WalletError::Bus("io".to_owned()),
    }
}

/// The Secret Service, reached on a fresh connection per operation.
#[derive(Clone, Debug)]
pub struct Wallet {
    /// The bus address; `None` is the session bus.
    address: Option<String>,
    call: Duration,
    op: Duration,
}

impl Wallet {
    /// The desktop's Secret Service on the session bus.
    pub fn session() -> Wallet {
        Wallet {
            address: None,
            call: CALL_LIMIT,
            op: OP_LIMIT,
        }
    }

    /// The Secret Service on the bus at `address` (tests: a private bus with the fake).
    pub fn at(address: &str) -> Wallet {
        Wallet {
            address: Some(address.to_owned()),
            call: CALL_LIMIT,
            op: OP_LIMIT,
        }
    }

    /// Other limits for one call and one operation.
    pub fn with_limits(self, call: Duration, op: Duration) -> Wallet {
        Wallet { call, op, ..self }
    }

    /// The saved PIN for `serial`, if exactly one item names it.
    pub async fn find(&self, serial: &str) -> Result<Found, WalletError> {
        self.bounded_op(async {
            let open = self.open().await?;
            let session = open.open_session().await?;
            let found = open.find(&session, serial).await;
            open.close_session(&session).await;
            found
        })
        .await
    }

    /// Stores `pin` as the only item for `serial` (every existing match is deleted first).
    pub async fn save(&self, serial: &str, label: &str, pin: &Pin) -> Result<(), WalletError> {
        self.bounded_op(async {
            let open = self.open().await?;
            let session = open.open_session().await?;
            let saved = open.save(&session, serial, label, pin).await;
            open.close_session(&session).await;
            saved
        })
        .await
    }

    /// Deletes every item for `serial`; the number deleted.
    pub async fn forget(&self, serial: &str) -> Result<usize, WalletError> {
        self.bounded_op(async { self.open().await?.delete_matches(serial).await })
            .await
    }

    async fn bounded_op<T>(
        &self,
        op: impl Future<Output = Result<T, WalletError>>,
    ) -> Result<T, WalletError> {
        tokio::time::timeout(self.op, op)
            .await
            .unwrap_or(Err(WalletError::Timeout))
    }

    /// Connects, finds the default collection and checks it is unlocked.
    async fn open(&self) -> Result<Open, WalletError> {
        let conn = bounded(self.call, async {
            match &self.address {
                None => Connection::session().await,
                Some(address) => {
                    zbus::connection::Builder::address(address.as_str())?
                        .build()
                        .await
                }
            }
        })
        .await?;
        let open = Open {
            conn,
            call: self.call,
            collection: None,
        };
        let collection: OwnedObjectPath = open
            .call_for(SERVICE_PATH, SERVICE_IFACE, "ReadAlias", &("default",))
            .await?;
        if collection.as_str() == "/" {
            return Err(WalletError::Bus("no default collection".to_owned()));
        }
        let locked: bool = open
            .property(collection.as_str(), COLLECTION_IFACE, "Locked")
            .await?;
        if locked {
            return Err(WalletError::Locked);
        }
        Ok(Open {
            collection: Some(collection),
            ..open
        })
    }
}

/// [`Wallet::session`]`.forget(serial)` with the error as its text (the undo step's hook).
pub async fn forget_saved(serial: String) -> Result<usize, String> {
    Wallet::session()
        .forget(&serial)
        .await
        .map_err(|e| e.to_string())
}

/// `call` bounded by `limit`, its error mapped.
async fn bounded<T>(
    limit: Duration,
    call: impl Future<Output = zbus::Result<T>>,
) -> Result<T, WalletError> {
    match tokio::time::timeout(limit, call).await {
        Ok(result) => result.map_err(wallet_error),
        Err(_) => Err(WalletError::Timeout),
    }
}

/// The one place every Secret Service call is built (design A20): addressed to the service and
/// sent with the no-auto-start flag, so the bus never starts a secret service for Lantern; with
/// no owner of the name the bus answers `ServiceUnknown`, which is "no secret service".
fn method_call<'a>(
    path: &'a str,
    interface: &'a str,
    method: &'a str,
) -> zbus::Result<zbus::message::Builder<'a>> {
    Message::method_call(path, method)?
        .destination(SERVICE)?
        .interface(interface)?
        .with_flags(Flags::NoAutoStart)
}

/// One operation's connection, with the unlocked default collection.
struct Open {
    conn: Connection,
    call: Duration,
    collection: Option<OwnedObjectPath>,
}

impl Open {
    /// Sends one call built by [`method_call`] and waits (bounded) for its reply; an error
    /// reply is mapped like any other `zbus::Error`.
    async fn call<B>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &B,
    ) -> Result<Message, WalletError>
    where
        B: serde::Serialize + DynamicType,
    {
        let message = method_call(path, interface, method)
            .and_then(|builder| builder.build(body))
            .map_err(wallet_error)?;
        let serial = message.primary_header().serial_num();
        // Subscribed before the call is sent, so its reply cannot be missed.
        let mut incoming = MessageStream::from(&self.conn);
        bounded(self.call, async {
            self.conn.send(&message).await?;
            while let Some(reply) = incoming.next().await {
                let reply = reply?;
                if reply.header().reply_serial() != Some(serial) {
                    continue;
                }
                return match reply.message_type() {
                    MessageType::Error => Err(zbus::Error::from(reply)),
                    _ => Ok(reply),
                };
            }
            Err(zbus::Error::InvalidReply)
        })
        .await
    }

    /// [`Open::call`], its reply's body deserialized.
    async fn call_for<R, B>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &B,
    ) -> Result<R, WalletError>
    where
        R: serde::de::DeserializeOwned + Type,
        B: serde::Serialize + DynamicType,
    {
        let reply = self.call(path, interface, method, body).await?;
        let body = reply.body();
        body.deserialize::<R>()
            .map_err(|_| WalletError::Bus("io".to_owned()))
    }

    /// One property read (`Properties.Get`, nothing cached).
    async fn property<R>(&self, path: &str, interface: &str, name: &str) -> Result<R, WalletError>
    where
        R: TryFrom<OwnedValue>,
    {
        let value: OwnedValue = self
            .call_for(path, PROPERTIES_IFACE, "Get", &(interface, name))
            .await?;
        R::try_from(value).map_err(|_| WalletError::Bus("io".to_owned()))
    }

    async fn open_session(&self) -> Result<OwnedObjectPath, WalletError> {
        let (_output, session): (OwnedValue, OwnedObjectPath) = self
            .call_for(
                SERVICE_PATH,
                SERVICE_IFACE,
                "OpenSession",
                &("plain", Value::from("")),
            )
            .await?;
        Ok(session)
    }

    /// Best effort: the session also ends with the connection.
    async fn close_session(&self, session: &OwnedObjectPath) {
        let _ = self
            .call(session.as_str(), SESSION_IFACE, "Close", &())
            .await;
    }

    /// The unlocked and locked items for `serial`, in the default collection only (its own
    /// `SearchItems`, design A20). That search answers paths only, so each item's `Locked` is
    /// read: a locked item is never read or deleted (it makes the operation `Locked`).
    async fn search(
        &self,
        serial: &str,
    ) -> Result<(Vec<OwnedObjectPath>, Vec<OwnedObjectPath>), WalletError> {
        let collection = self.collection.as_ref().expect("opened");
        let query = HashMap::from([("application", APPLICATION), ("serial", serial)]);
        let found: Vec<OwnedObjectPath> = self
            .call_for(
                collection.as_str(),
                COLLECTION_IFACE,
                "SearchItems",
                &(query,),
            )
            .await?;
        let (mut unlocked, mut locked) = (Vec::new(), Vec::new());
        for item in found {
            if self
                .property::<bool>(item.as_str(), ITEM_IFACE, "Locked")
                .await?
            {
                locked.push(item);
            } else {
                unlocked.push(item);
            }
        }
        Ok((unlocked, locked))
    }

    async fn find(&self, session: &OwnedObjectPath, serial: &str) -> Result<Found, WalletError> {
        let (unlocked, locked) = self.search(serial).await?;
        if !locked.is_empty() {
            return Err(WalletError::Locked);
        }
        let item = match unlocked.as_slice() {
            [] => return Ok(Found::Absent),
            [item] => item,
            more => return Ok(Found::Ambiguous(more.len())),
        };
        let attrs: HashMap<String, String> = self
            .property(item.as_str(), ITEM_IFACE, "Attributes")
            .await?;
        if attrs.get("application").map(String::as_str) != Some(APPLICATION)
            || attrs.get("serial").map(String::as_str) != Some(serial)
        {
            tracing::warn!(serial, "wallet item does not name this phone; not used");
            return Ok(Found::Absent);
        }
        let reply = self
            .call(item.as_str(), ITEM_IFACE, "GetSecret", &(session,))
            .await?;
        // (session, parameters, value, content type), the value borrowed from zbus's message
        // buffer and copied once into a Pin of its exact size (no growing Vec of ours).
        let body = reply.body();
        let found = body
            .deserialize::<(OwnedObjectPath, &[u8], &[u8], &str)>()
            .map(|(_, _, value, _)| Pin::from_secret(value))
            .map_err(|_| WalletError::Bus("io".to_owned()))?;
        drop(body);
        drop(reply);
        match found {
            Ok(pin) => Ok(Found::Pin(pin)),
            Err(_) => {
                tracing::warn!(serial, "wallet item is not a PIN; deleting it");
                let _ = self.delete(item).await;
                Ok(Found::Absent)
            }
        }
    }

    async fn save(
        &self,
        session: &OwnedObjectPath,
        serial: &str,
        label: &str,
        pin: &Pin,
    ) -> Result<(), WalletError> {
        self.delete_matches(serial).await?;
        let collection = self.collection.as_ref().expect("opened");
        let attrs = HashMap::from([("application", APPLICATION), ("serial", serial)]);
        let props = HashMap::from([
            (LABEL, Value::from(label)),
            (ATTRIBUTES, Value::from(attrs)),
        ]);
        let no_params: &[u8] = &[];
        // The digits are borrowed from the Pin: no copy of ours outside it.
        let secret = (session, no_params, pin.digits().as_bytes(), "text/plain");
        let (_item, prompt): (OwnedObjectPath, OwnedObjectPath) = self
            .call_for(
                collection.as_str(),
                COLLECTION_IFACE,
                "CreateItem",
                &(props, secret, true),
            )
            .await?;
        if prompt.as_str() != "/" {
            return Err(WalletError::PromptNeeded);
        }
        Ok(())
    }

    /// Deletes every unlocked item for `serial`; a locked one is `Locked` afterwards.
    async fn delete_matches(&self, serial: &str) -> Result<usize, WalletError> {
        let (unlocked, locked) = self.search(serial).await?;
        for item in &unlocked {
            self.delete(item).await?;
        }
        if !locked.is_empty() {
            return Err(WalletError::Locked);
        }
        Ok(unlocked.len())
    }

    async fn delete(&self, item: &OwnedObjectPath) -> Result<(), WalletError> {
        let prompt: OwnedObjectPath = self
            .call_for(item.as_str(), ITEM_IFACE, "Delete", &())
            .await?;
        if prompt.as_str() != "/" {
            return Err(WalletError::PromptNeeded);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Item 7 (DAY-2, design A20): every call is built in one place, with the no-auto-start
    /// flag, addressed to the service; nothing else in the client builds or sends a call.
    #[test]
    fn every_call_is_built_in_one_place_without_auto_start() {
        let message = method_call(SERVICE_PATH, SERVICE_IFACE, "ReadAlias")
            .unwrap()
            .build(&("default",))
            .unwrap();
        assert!(message
            .primary_header()
            .flags()
            .contains(Flags::NoAutoStart));
        assert_eq!(
            message.header().destination().map(|d| d.to_string()),
            Some(SERVICE.to_owned())
        );
        let source = include_str!("secrets.rs");
        let code = &source[..source.find("#[cfg(test)]").unwrap()];
        assert_eq!(
            code.matches("Message::method_call(").count(),
            1,
            "one builder"
        );
        assert_eq!(
            code.matches("method_call(path, interface, method)").count(),
            1
        );
        assert_eq!(code.matches(".send(").count(), 1, "one sender");
        for other in ["Proxy", "call_method", "get_property", "call_with_flags"] {
            assert!(!code.contains(other), "{other}");
        }
    }

    #[test]
    fn limits_are_5_and_10_seconds() {
        assert_eq!(CALL_LIMIT, Duration::from_secs(5));
        assert_eq!(OP_LIMIT, Duration::from_secs(10));
    }

    #[test]
    fn pin_allowed_refuses_wireless_and_generic() {
        for ok in ["ZD222LMDFV", "20e9318"] {
            assert_eq!(pin_allowed(ok), Ok(()), "{ok}");
        }
        for wireless in [
            "192.168.1.5:5555",
            "[fe80::1]:5555",
            "adb-ZD222LMDFV-x1._adb-tls-connect._tcp",
        ] {
            assert_eq!(
                pin_allowed(wireless),
                Err(NotAllowed::Wireless),
                "{wireless}"
            );
        }
        for generic in [
            "0123456789ABCDEF",
            "0123456789abcdef",
            "0123456789",
            "0000000000000000",
            "1234567890ABCDEF",
            "unknown",
            "emulator-5554",
            "",
        ] {
            assert_eq!(
                pin_allowed(generic),
                Err(NotAllowed::Generic),
                "{generic:?}"
            );
        }
        assert_eq!(NotAllowed::Wireless.reason(), "wireless connection");
        assert_eq!(NotAllowed::Generic.reason(), "generic serial");
    }

    #[test]
    fn wallet_error_display_has_no_message() {
        assert_eq!(
            WalletError::Bus("org.freedesktop.Secret.Error.IsLocked".into()).to_string(),
            "bus error org.freedesktop.Secret.Error.IsLocked"
        );
        assert_eq!(WalletError::NoService.to_string(), "no secret service");
        assert_eq!(WalletError::Locked.to_string(), "wallet locked");
        assert_eq!(
            WalletError::PromptNeeded.to_string(),
            "a wallet prompt is needed"
        );
        assert_eq!(WalletError::Timeout.to_string(), "timed out");
    }
}
