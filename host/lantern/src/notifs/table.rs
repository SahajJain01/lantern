//! The notifications task's pure state: which phone notification is shown under which server
//! id ([`Table`], at most [`MAX_TRACKED`] per phone, oldest dropped first), the per-app rate
//! limit ([`Limiter`]) and the shown texts ([`texts`]). No I/O, no clock of its own: every time
//! comes in as an argument, so tests drive it with made-up instants.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use crate::notices::escape_markup;

/// Notifications tracked per phone; a new key past this drops the oldest (the task closes it:
/// nothing of a phone may outlive its session untracked).
pub const MAX_TRACKED: usize = 256;
/// Notifications an app may show at once before the rate limit holds it back.
pub const BURST: u32 = 5;
/// One more notification per app every `REFILL` once the burst is spent.
pub const REFILL: Duration = Duration::from_secs(2);
/// Rate-limit buckets kept before idle ones are pruned (a bound on memory, not a policy).
const MAX_BUCKETS: usize = 1024;

/// A shown phone notification: its server id, its app, and the session that showed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tracked {
    pub id: u32,
    pub pkg: String,
    pub user: u32,
    pub session: u64,
    /// The server's serial number of its reply to the `Notify` that showed it last (0:
    /// unknown). A `NotificationClosed` the server sent before that reply is older than this
    /// showing and must not forget it.
    pub shown_at: u32,
}

/// Per phone (serial): key → [`Tracked`], in insertion order, at most [`MAX_TRACKED`] each.
#[derive(Debug, Default)]
pub struct Table {
    phones: HashMap<String, VecDeque<(String, Tracked)>>,
}

impl Table {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, serial: &str, key: &str) -> Option<&Tracked> {
        self.phones
            .get(serial)?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, t)| t)
    }

    /// Tracks `key` of `serial` as `t` (an existing entry is replaced in place). Returns the
    /// oldest entry when a new key pushed the phone past [`MAX_TRACKED`].
    pub fn insert(&mut self, serial: &str, key: &str, t: Tracked) -> Option<Tracked> {
        let list = self.phones.entry(serial.to_owned()).or_default();
        if let Some((_, old)) = list.iter_mut().find(|(k, _)| k == key) {
            *old = t;
            return None;
        }
        list.push_back((key.to_owned(), t));
        if list.len() > MAX_TRACKED {
            return list.pop_front().map(|(_, t)| t);
        }
        None
    }

    pub fn remove(&mut self, serial: &str, key: &str) -> Option<Tracked> {
        let list = self.phones.get_mut(serial)?;
        let at = list.iter().position(|(k, _)| k == key)?;
        let (_, t) = list.remove(at)?;
        if list.is_empty() {
            self.phones.remove(serial);
        }
        Some(t)
    }

    /// The entry shown under server id `id`: (serial, key, entry).
    pub fn by_id(&self, id: u32) -> Option<(String, String, Tracked)> {
        self.phones.iter().find_map(|(serial, list)| {
            list.iter()
                .find(|(_, t)| t.id == id)
                .map(|(key, t)| (serial.clone(), key.clone(), t.clone()))
        })
    }

    /// Forgets the entry shown under `id`; whether there was one.
    pub fn forget_id(&mut self, id: u32) -> bool {
        match self.by_id(id) {
            Some((serial, key, _)) => self.remove(&serial, &key).is_some(),
            None => false,
        }
    }

    /// Every entry of `serial` shown by its session `upto` or an earlier one; a later
    /// session's entries stay.
    pub fn take_phone(&mut self, serial: &str, upto: u64) -> Vec<Tracked> {
        let Some(list) = self.phones.get_mut(serial) else {
            return Vec::new();
        };
        let (gone, kept): (VecDeque<_>, VecDeque<_>) =
            list.drain(..).partition(|(_, t)| t.session <= upto);
        *list = kept;
        if list.is_empty() {
            self.phones.remove(serial);
        }
        gone.into_iter().map(|(_, t)| t).collect()
    }

    /// Every entry of every phone.
    pub fn take_all(&mut self) -> Vec<Tracked> {
        self.phones
            .drain()
            .flat_map(|(_, list)| list.into_iter().map(|(_, t)| t))
            .collect()
    }

    /// Entries tracked for `serial`.
    pub fn len(&self, serial: &str) -> usize {
        self.phones.get(serial).map_or(0, VecDeque::len)
    }
}

/// One app's token bucket.
#[derive(Debug)]
struct Bucket {
    tokens: u32,
    /// When `tokens` was last refilled (or the bucket last found full).
    at: Instant,
    /// Notifications refused since the last admitted one.
    dropped: u32,
}

/// Token buckets per (serial, pkg, user): `burst` at once, then one per `refill`.
#[derive(Debug)]
pub struct Limiter {
    burst: u32,
    refill: Duration,
    buckets: HashMap<(String, String, u32), Bucket>,
}

impl Limiter {
    pub fn new(burst: u32, refill: Duration) -> Self {
        Self {
            burst,
            refill,
            buckets: HashMap::new(),
        }
    }

    /// Whether one more notification of (serial, pkg, user) may show at `now`; a refusal is
    /// counted for [`Self::take_dropped`].
    pub fn admit(&mut self, serial: &str, pkg: &str, user: u32, now: Instant) -> bool {
        let id = (serial.to_owned(), pkg.to_owned(), user);
        if !self.buckets.contains_key(&id) && self.buckets.len() >= MAX_BUCKETS {
            self.prune(now);
        }
        let (burst, refill) = (self.burst, self.refill);
        let bucket = self.buckets.entry(id).or_insert(Bucket {
            tokens: burst,
            at: now,
            dropped: 0,
        });
        refill_bucket(bucket, burst, refill, now);
        if bucket.tokens > 0 {
            bucket.tokens -= 1;
            true
        } else {
            bucket.dropped = bucket.dropped.saturating_add(1);
            false
        }
    }

    /// How many were refused since the last call (or the bucket's start); resets to 0.
    pub fn take_dropped(&mut self, serial: &str, pkg: &str, user: u32) -> u32 {
        self.buckets
            .get_mut(&(serial.to_owned(), pkg.to_owned(), user))
            .map_or(0, |b| std::mem::take(&mut b.dropped))
    }

    /// Every bucket's refused count since the last take, of `serial` only (every phone's with
    /// `None`), as (serial, pkg, user, count) for the counts above 0; each resets to 0.
    pub fn take_all_dropped(&mut self, serial: Option<&str>) -> Vec<(String, String, u32, u32)> {
        let mut out: Vec<(String, String, u32, u32)> = self
            .buckets
            .iter_mut()
            .filter(|((s, _, _), b)| b.dropped > 0 && serial.is_none_or(|serial| s == serial))
            .map(|((s, pkg, user), b)| {
                (
                    s.clone(),
                    pkg.clone(),
                    *user,
                    std::mem::take(&mut b.dropped),
                )
            })
            .collect();
        out.sort();
        out
    }

    /// Drops buckets that are full again with nothing counted (they'd start the same), then,
    /// if still at the bound, the least recently refilled ones.
    fn prune(&mut self, now: Instant) {
        let (burst, refill) = (self.burst, self.refill);
        self.buckets.retain(|_, b| {
            refill_bucket(b, burst, refill, now);
            b.tokens < burst || b.dropped > 0
        });
        while self.buckets.len() >= MAX_BUCKETS {
            let Some(oldest) = self
                .buckets
                .iter()
                .min_by_key(|(_, b)| b.at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.buckets.remove(&oldest);
        }
    }
}

fn refill_bucket(bucket: &mut Bucket, burst: u32, refill: Duration, now: Instant) {
    if bucket.tokens >= burst {
        bucket.at = now;
        return;
    }
    let elapsed = now.saturating_duration_since(bucket.at);
    let steps = (elapsed.as_nanos() / refill.as_nanos().max(1)) as u64;
    if steps == 0 {
        return;
    }
    let tokens = u64::from(bucket.tokens) + steps;
    if tokens >= u64::from(burst) {
        bucket.tokens = burst;
        bucket.at = now;
    } else {
        bucket.tokens = tokens as u32;
        bucket.at += refill * steps as u32;
    }
}

/// (summary, body): the title (else `app_label` when blank after trim), and the text escaped
/// for markup. Plasma shows the summary as plain text, so only the body is escaped.
pub fn texts(title: &str, text: &str, app_label: &str) -> (String, String) {
    let summary = if title.trim().is_empty() {
        app_label
    } else {
        title
    };
    (summary.to_owned(), escape_markup(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracked(id: u32) -> Tracked {
        Tracked {
            id,
            pkg: "com.example.chat".into(),
            user: 0,
            session: 1,
            shown_at: 0,
        }
    }

    #[test]
    fn limiter_burst_then_refill() {
        let mut limiter = Limiter::new(BURST, REFILL);
        let t0 = Instant::now();
        for i in 0..5 {
            assert!(limiter.admit("s", "p", 0, t0), "admit #{i}");
        }
        assert!(!limiter.admit("s", "p", 0, t0), "the 6th within the burst");
        // Just short of one refill: still nothing.
        assert!(!limiter.admit("s", "p", 0, t0 + Duration::from_millis(1999)));
        assert_eq!(limiter.take_dropped("s", "p", 0), 2);
        assert_eq!(limiter.take_dropped("s", "p", 0), 0);
        // 15 refused in one burst, then one per refill.
        let mut limiter = Limiter::new(BURST, REFILL);
        let admitted = (0..20).filter(|_| limiter.admit("s", "p", 0, t0)).count();
        assert_eq!(admitted, 5);
        let t1 = t0 + Duration::from_millis(2100);
        assert!(limiter.admit("s", "p", 0, t1));
        assert!(!limiter.admit("s", "p", 0, t1));
        assert_eq!(limiter.take_dropped("s", "p", 0), 16);
        assert_eq!(limiter.take_dropped("s", "p", 0), 0);
        // Exactly the brief's case: 6th refused, +2 s one more, then take_dropped is 1, then 0.
        let mut limiter = Limiter::new(BURST, REFILL);
        for _ in 0..5 {
            assert!(limiter.admit("s", "p", 0, t0));
        }
        assert!(!limiter.admit("s", "p", 0, t0));
        assert!(limiter.admit("s", "p", 0, t0 + REFILL));
        assert_eq!(limiter.take_dropped("s", "p", 0), 1);
        assert_eq!(limiter.take_dropped("s", "p", 0), 0);
        // A long quiet stretch refills to the burst, never past it.
        let later = t0 + Duration::from_secs(3600);
        assert_eq!(
            (0..10)
                .filter(|_| limiter.admit("s", "p", 0, later))
                .count(),
            5
        );
    }

    #[test]
    fn limiter_is_per_phone_pkg_user() {
        let mut limiter = Limiter::new(BURST, REFILL);
        let t0 = Instant::now();
        for _ in 0..5 {
            assert!(limiter.admit("s", "p", 0, t0));
        }
        assert!(!limiter.admit("s", "p", 0, t0));
        assert!(limiter.admit("s2", "p", 0, t0), "another phone");
        assert!(limiter.admit("s", "q", 0, t0), "another app");
        assert!(limiter.admit("s", "p", 10, t0), "another user");
        assert_eq!(limiter.take_dropped("s", "p", 0), 1);
        assert_eq!(limiter.take_dropped("s2", "p", 0), 0);
        assert_eq!(limiter.take_dropped("s", "p", 10), 0);
        assert_eq!(limiter.take_dropped("nobody", "p", 0), 0);
    }

    #[test]
    fn take_all_dropped_per_phone_or_all() {
        let mut limiter = Limiter::new(BURST, REFILL);
        let t0 = Instant::now();
        for (serial, pkg, n) in [("a", "p", 7), ("a", "q", 6), ("b", "p", 8), ("c", "p", 3)] {
            for _ in 0..n {
                limiter.admit(serial, pkg, 0, t0);
            }
        }
        assert_eq!(
            limiter.take_all_dropped(Some("a")),
            [
                ("a".into(), "p".into(), 0, 2),
                ("a".into(), "q".into(), 0, 1)
            ]
        );
        assert!(limiter.take_all_dropped(Some("a")).is_empty(), "reset");
        assert_eq!(
            limiter.take_all_dropped(None),
            [("b".into(), "p".into(), 0, 3)]
        );
        assert!(limiter.take_all_dropped(None).is_empty());
        assert_eq!(limiter.take_dropped("b", "p", 0), 0);
    }

    #[test]
    fn limiter_buckets_stay_bounded() {
        let mut limiter = Limiter::new(BURST, REFILL);
        let t0 = Instant::now();
        for i in 0..(MAX_BUCKETS * 3) {
            limiter.admit("s", &format!("p{i}"), 0, t0);
        }
        assert!(limiter.buckets.len() <= MAX_BUCKETS);
    }

    #[test]
    fn table_evicts_oldest_past_256() {
        let mut table = Table::new();
        for i in 0..MAX_TRACKED as u32 {
            assert_eq!(table.insert("s", &format!("k{i}"), tracked(i + 1)), None);
        }
        // Another phone has its own 256.
        assert_eq!(table.insert("other", "k0", tracked(9000)), None);
        // Replacing an existing key evicts nothing.
        assert_eq!(table.insert("s", "k5", tracked(6)), None);
        assert_eq!(table.len("s"), MAX_TRACKED);
        assert_eq!(
            table.insert("s", "new", tracked(1000)),
            Some(tracked(1)),
            "the oldest goes"
        );
        assert_eq!(table.get("s", "k0"), None);
        assert_eq!(table.get("s", "k1"), Some(&tracked(2)));
        assert_eq!(table.get("s", "new"), Some(&tracked(1000)));
        assert_eq!(table.len("s"), MAX_TRACKED);
        assert_eq!(table.get("other", "k0"), Some(&tracked(9000)));
    }

    /// A1: a session end takes that session's entries and earlier ones, never a later one's.
    #[test]
    fn take_phone_stops_at_its_session() {
        let mut table = Table::new();
        let at = |id, session| Tracked {
            session,
            ..tracked(id)
        };
        table.insert("a", "k1", at(1, 3));
        table.insert("a", "k2", at(2, 4));
        table.insert("a", "k3", at(3, 5));
        table.insert("b", "k1", at(4, 3));
        let ids = |v: Vec<Tracked>| v.iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids(table.take_phone("a", 4)), [1, 2]);
        assert_eq!(
            table.get("a", "k3"),
            Some(&at(3, 5)),
            "a later session stays"
        );
        assert_eq!(table.len("b"), 1, "another phone stays");
        assert!(table.take_phone("a", 4).is_empty());
        assert_eq!(ids(table.take_phone("a", 5)), [3]);
        assert_eq!(table.len("a"), 0);
    }

    #[test]
    fn by_id_and_forget_id() {
        let mut table = Table::new();
        table.insert("a", "k1", tracked(1));
        table.insert("b", "k1", tracked(2));
        assert_eq!(
            table.by_id(2),
            Some(("b".to_owned(), "k1".to_owned(), tracked(2)))
        );
        assert_eq!(table.by_id(3), None);
        assert!(table.forget_id(2));
        assert!(!table.forget_id(2));
        assert_eq!(table.by_id(2), None);
        assert_eq!(table.get("a", "k1"), Some(&tracked(1)));
        assert_eq!(table.remove("a", "k1"), Some(tracked(1)));
        assert_eq!(table.remove("a", "k1"), None);
        table.insert("a", "x", tracked(5));
        table.insert("a", "y", tracked(6));
        table.insert("b", "z", tracked(7));
        let mut a: Vec<u32> = table.take_phone("a", 1).iter().map(|t| t.id).collect();
        a.sort();
        assert_eq!(a, [5, 6]);
        assert!(table.take_phone("a", 1).is_empty());
        assert_eq!(table.take_all(), [tracked(7)]);
        assert!(table.take_all().is_empty());
    }

    #[test]
    fn texts_blank_title_uses_app_label_and_escapes_body() {
        assert_eq!(
            texts("  \n", "<b>&", "Chat"),
            ("Chat".to_owned(), "&lt;b&gt;&amp;".to_owned())
        );
        assert_eq!(
            texts("<b>Title & co</b>", "plain", "Chat"),
            ("<b>Title & co</b>".to_owned(), "plain".to_owned()),
            "the summary stays raw"
        );
    }
}
