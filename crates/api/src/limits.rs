//! Limits on how often something may be tried, held in memory. Enough for one API process; a restart clears them.
//!
//! Keys are hashed with a secret of the process, so nothing a visitor types is kept. Entries go when
//! they no longer matter, and there is a ceiling that no flood of new keys can pass.

use crate::error::{AppError, Result};
use axum::http::StatusCode;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Entries in one table. When it is half full the older half is let go, so adding never takes long.
const CEILING: usize = 100_000;

type Key = [u8; 16];
struct Kept<V> {
    value: V,
    until: Instant,
}
struct Table<V> {
    new: HashMap<Key, Kept<V>>,
    old: HashMap<Key, Kept<V>>,
}
impl<V> Default for Table<V> {
    fn default() -> Self {
        Self { new: HashMap::new(), old: HashMap::new() }
    }
}
impl<V> Table<V> {
    fn entry(&mut self, key: Key, make: impl FnOnce() -> V) -> &mut Kept<V> {
        let now = Instant::now();
        let known = self.new.remove(&key).or_else(|| self.old.remove(&key)).filter(|k| k.until > now);
        if self.new.len() >= CEILING / 2 {
            self.old = std::mem::take(&mut self.new);
        }
        self.new.entry(key).or_insert(known.unwrap_or_else(|| Kept { value: make(), until: now }))
    }
    fn get(&self, key: &Key) -> Option<&V> {
        self.new.get(key).or_else(|| self.old.get(key)).filter(|k| k.until > Instant::now()).map(|k| &k.value)
    }
    fn remove(&mut self, key: &Key) {
        self.new.remove(key);
        self.old.remove(key);
    }
    fn expire(&mut self) {
        let now = Instant::now();
        self.new.retain(|_, k| k.until > now);
        self.old.retain(|_, k| k.until > now);
        self.new.shrink_to(1024);
        self.old.shrink_to(1024);
    }
    fn len(&self) -> usize {
        self.new.len() + self.old.len()
    }
}

struct Tries {
    count: u32,
    since: Instant,
    held_until: Option<Instant>,
}

/// How many failures are let pass, and what happens after them.
pub struct Rule {
    allowed: u32,
    /// Failures older than this do not count.
    window: Duration,
    hold: Duration,
    /// The hold doubles with each further failure, up to this.
    longest: Duration,
}
impl Rule {
    pub const fn allowed(&self) -> u32 {
        self.allowed
    }
}
/// Wrong passwords and codes from one address for one account, or within one session.
pub const PAIR: Rule =
    Rule { allowed: 8, window: Duration::from_secs(86_400), hold: Duration::from_secs(60), longest: Duration::from_secs(900) };
/// Wrong codes for one account from anywhere. Only someone who knows the password gets this far. 20 tries are free, 7 more
/// take an hour together, and then there is one an hour: about 50 in the first day and as many in each day after, however
/// many addresses they come from. A browser that has signed in to the account before is let past it and has only its own
/// counter by the rule above, which leaves about 110 a day. A new password ends all of them.
pub const CODES: Rule =
    Rule { allowed: 20, window: Duration::from_secs(86_400), hold: Duration::from_secs(30), longest: Duration::from_secs(3600) };
/// Wrong passwords for one account from anywhere. It never holds: a stranger could shut anybody out. The account only gets slower.
pub const ACCOUNT: Rule = Rule { allowed: 20, window: Duration::from_secs(3600), hold: Duration::ZERO, longest: Duration::ZERO };
pub const SLOW: Duration = Duration::from_secs(3);

pub struct Limits {
    salt: [u8; 32],
    /// Tokens left, and when that was so.
    buckets: Mutex<Table<(f64, Instant)>>,
    tries: Mutex<Table<Tries>>,
    /// Failed sign-ins that are counted instead of written down one by one.
    pub unknown_accounts: AtomicU64,
    pub known_accounts: AtomicU64,
    /// Failures of single sign-on that got no line of their own in the system log.
    pub sso_failures: AtomicU64,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            salt: rand::random(),
            buckets: Default::default(),
            tries: Default::default(),
            unknown_accounts: AtomicU64::new(0),
            known_accounts: AtomicU64::new(0),
            sso_failures: AtomicU64::new(0),
        }
    }
}

/// One visitor: an address, or the /64 that a connection with IPv6 has to itself.
pub fn visitor(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let [a, b, c, d, ..] = v6.segments();
            format!("{}/64", Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
        }
    }
}

impl Limits {
    fn key(&self, name: &str) -> Key {
        let mut message = self.salt.to_vec();
        message.extend_from_slice(name.as_bytes());
        let mut key = [0; 16];
        key.copy_from_slice(&crate::crypto::sha256(&message)[..16]);
        key
    }

    /// Takes one token from `name`, which refills `per_minute` tokens a minute up to `burst`.
    pub fn take(&self, name: &str, per_minute: f64, burst: f64) -> Result<()> {
        let key = self.key(name);
        let Ok(mut table) = self.buckets.lock() else { return Ok(()) };
        let now = Instant::now();
        let kept = table.entry(key, || (burst, now));
        let (tokens, last) = kept.value;
        let tokens = (tokens + last.elapsed().as_secs_f64() * per_minute / 60.0).min(burst);
        let left = if tokens < 1.0 { tokens } else { tokens - 1.0 };
        // A full bucket is the same as none, so it is kept only until it would be full again.
        *kept = Kept { value: (left, now), until: now + Duration::from_secs_f64((burst - left) * 60.0 / per_minute) };
        if tokens < 1.0 {
            return Err(AppError::rate_limited(((1.0 - tokens) * 60.0 / per_minute).ceil() as u64));
        }
        Ok(())
    }
    pub fn take_for(&self, what: &str, ip: IpAddr, per_minute: f64, burst: f64) -> Result<()> {
        self.take(&format!("{what}:{}", visitor(ip)), per_minute, burst)
    }

    /// Refuses while `name` is held.
    pub fn check(&self, name: &str) -> Result<()> {
        let key = self.key(name);
        let Ok(table) = self.tries.lock() else { return Ok(()) };
        let left = table.get(&key).and_then(|t| t.held_until).map(|u| u.saturating_duration_since(Instant::now()));
        match left.filter(|l| !l.is_zero()) {
            Some(left) => {
                let seconds = left.as_secs() + 1;
                let mut e = AppError::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "locked_out",
                    format!("Too many wrong tries. Wait {seconds} seconds and try again."),
                );
                e.retry_after = Some(seconds);
                Err(e)
            }
            None => Ok(()),
        }
    }
    /// Counts a try before its outcome is known, so that many at once cannot slip through together. `cleared` takes it back.
    pub fn count(&self, name: &str, rule: &Rule) -> u32 {
        let key = self.key(name);
        let Ok(mut table) = self.tries.lock() else { return 0 };
        let now = Instant::now();
        let kept = table.entry(key, || Tries { count: 0, since: now, held_until: None });
        let t = &mut kept.value;
        if t.since.elapsed() > rule.window {
            *t = Tries { count: 0, since: now, held_until: None };
        }
        t.count = t.count.saturating_add(1);
        let count = t.count;
        if count >= rule.allowed && !rule.hold.is_zero() {
            t.held_until = Some(now + (rule.hold * (1 << (count - rule.allowed).min(10))).min(rule.longest));
        }
        kept.until = (t.since + rule.window).max(t.held_until.unwrap_or(now));
        count
    }
    /// Takes back one count: the try was good, but earlier failures still stand.
    pub fn uncount(&self, name: &str, rule: &Rule) {
        let key = self.key(name);
        if let Ok(mut table) = self.tries.lock()
            && let Some(kept) = table.new.get_mut(&key)
        {
            kept.value.count = kept.value.count.saturating_sub(1);
            if kept.value.count < rule.allowed {
                kept.value.held_until = None;
            }
        }
    }
    pub fn cleared(&self, name: &str) {
        let key = self.key(name);
        if let Ok(mut table) = self.tries.lock() {
            table.remove(&key);
        }
    }
    /// Failures in the window that has not ended yet.
    pub fn tries(&self, name: &str) -> u32 {
        let key = self.key(name);
        self.tries.lock().ok().and_then(|t| t.get(&key).map(|t| t.count)).unwrap_or(0)
    }

    /// Lets go of what no longer matters. Runs on a timer.
    pub fn expire(&self) {
        if let Ok(mut t) = self.buckets.lock() {
            t.expire();
        }
        if let Ok(mut t) = self.tries.lock() {
            t.expire();
        }
    }
    pub fn entries(&self) -> usize {
        self.buckets.lock().map_or(0, |t| t.len()) + self.tries.lock().map_or(0, |t| t.len())
    }
    /// The counted failures since the last call: (unknown accounts, known accounts).
    pub fn take_counts(&self) -> (u64, u64) {
        (self.unknown_accounts.swap(0, Ordering::Relaxed), self.known_accounts.swap(0, Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bucket_empties_and_is_forgotten_once_full() {
        let l = Limits::default();
        for _ in 0..3 {
            l.take("a", 60_000.0, 3.0).unwrap();
        }
        assert_eq!(l.take("a", 60.0, 3.0).unwrap_err().code, "rate_limited");
        l.take("b", 60_000.0, 3.0).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        l.expire();
        assert_eq!(l.entries(), 1, "only the one that still refills is kept");
    }

    #[test]
    fn a_flood_of_keys_stays_under_the_ceiling() {
        let l = Limits::default();
        for n in 0..CEILING * 2 {
            l.take(&n.to_string(), 0.1, 3.0).unwrap();
        }
        assert!(l.entries() <= CEILING, "{}", l.entries());
        // The newest are still known.
        let last = (CEILING * 2 - 1).to_string();
        l.take(&last, 0.1, 3.0).unwrap();
        l.take(&last, 0.1, 3.0).unwrap();
        assert!(l.take(&last, 0.1, 3.0).is_err());
    }

    #[test]
    fn a_pair_is_held_and_an_account_is_not() {
        let l = Limits::default();
        for _ in 0..7 {
            l.count("pair", &PAIR);
            l.check("pair").unwrap();
        }
        l.count("pair", &PAIR);
        assert_eq!(l.check("pair").unwrap_err().retry_after, Some(60));
        l.count("pair", &PAIR);
        assert_eq!(l.check("pair").unwrap_err().retry_after, Some(120));
        l.cleared("pair");
        l.check("pair").unwrap();
        for _ in 0..500 {
            l.count("account", &ACCOUNT);
        }
        l.check("account").unwrap();
        assert_eq!(l.tries("account"), 500);
    }

    #[test]
    fn the_hold_on_codes_grows() {
        let l = Limits::default();
        let mut holds = vec![];
        for _ in 0..30 {
            l.count("codes", &CODES);
            holds.extend(l.check("codes").err().and_then(|e| e.retry_after));
        }
        assert_eq!(holds, [30, 60, 120, 240, 480, 960, 1920, 3600, 3600, 3600, 3600]);
    }

    #[test]
    fn addresses_group_as_visitors() {
        let v = |s: &str| visitor(s.parse().unwrap());
        assert_eq!(v("2404:6800:4001:80e::1"), v("2404:6800:4001:80e:ffff:1:2:3"));
        assert_ne!(v("2404:6800:4001:80e::1"), v("2404:6800:4001:80f::1"));
        assert_eq!(v("::ffff:192.0.2.1"), "192.0.2.1");
        assert_ne!(v("192.0.2.1"), v("192.0.2.2"));
    }
}
