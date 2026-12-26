//! Request and sign-in budgets, counted in memory over 15-minute windows.
use crate::ip::rate_limit_key;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

pub const WINDOW_MS: f64 = 15.0 * 60.0 * 1000.0;
pub const MAX_FAILURES_PER_ADDRESS: u32 = 30;
pub const MAX_FAILURES_PER_USERNAME: u32 = 10;
/// The counts live in memory. The cap keeps a flood of made-up usernames from
/// growing it without bound; the oldest windows go first.
pub const MAX_ENTRIES: usize = 10000;
/// Enough to tell usernames apart without keeping a huge one per entry.
const USERNAME_KEY_LENGTH: usize = 256;

#[derive(Clone, Copy)]
struct Window {
    count: u32,
    resets_at: f64,
}

/// What one request leaves of its budget.
pub struct Budget {
    pub limit: u32,
    pub remaining: u32,
    pub reset_seconds: u64,
    pub exceeded: bool,
}

/// Requests per address and window.
pub struct RateLimit {
    limit: u32,
    windows: Mutex<Windows>,
}

struct Windows {
    by_address: HashMap<String, Window>,
    /// How many there may be before the ones that ended are dropped.
    room: usize,
}

impl RateLimit {
    pub fn new(limit: u32) -> Self {
        RateLimit { limit, windows: Mutex::new(Windows { by_address: HashMap::new(), room: MAX_ENTRIES }) }
    }

    pub fn count(&self, address: &str, now: f64) -> Budget {
        let mut windows = self.windows.lock().unwrap();
        if windows.by_address.len() >= windows.room {
            windows.by_address.retain(|_, window| window.resets_at > now);
            // Doubled, so that a crowd of addresses isn't gone through on every
            // request.
            windows.room = MAX_ENTRIES.max(windows.by_address.len() * 2);
        }
        let fresh = Window { count: 0, resets_at: now + WINDOW_MS };
        let window = windows.by_address.entry(rate_limit_key(address)).or_insert(fresh);
        if window.resets_at <= now {
            *window = fresh;
        }
        window.count = window.count.saturating_add(1);
        Budget {
            limit: self.limit,
            remaining: self.limit.saturating_sub(window.count),
            reset_seconds: ((window.resets_at - now) / 1000.0).ceil() as u64,
            exceeded: window.count > self.limit,
        }
    }
}

/// Failed password sign-ins, counted per client address and per address and
/// username. Past either limit, sign-ins from that address (for that username)
/// aren't checked until the window ends, so the form can't be used to guess
/// passwords. The browser-wide RATE_LIMIT still applies on top of this.
#[derive(Default)]
pub struct LoginLimits {
    failures: Mutex<Failures>,
}

#[derive(Default)]
struct Failures {
    windows: HashMap<String, (u64, Window)>,
    /// The windows' keys by number, in the order they started, which is also
    /// the order they end in.
    order: BTreeMap<u64, String>,
    started: u64,
}

struct Keys {
    address: String,
    username: String,
}

fn keys(address: &str, username: &str) -> Keys {
    let source = rate_limit_key(address);
    let name: String = username.chars().take(USERNAME_KEY_LENGTH).collect();
    Keys { address: format!("address {source}"), username: format!("username {source} {name}") }
}

impl Failures {
    fn count(&mut self, key: &str, now: f64) -> u32 {
        match self.windows.get(key) {
            Some((_, window)) if window.resets_at > now => window.count,
            _ => {
                self.remove(key);
                0
            }
        }
    }

    fn remove(&mut self, key: &str) {
        if let Some((number, _)) = self.windows.remove(key) {
            self.order.remove(&number);
        }
    }

    fn add(&mut self, key: String, now: f64) {
        if let Some((_, window)) = self.windows.get_mut(&key).filter(|(_, window)| window.resets_at > now) {
            window.count += 1;
            return;
        }
        self.remove(&key);
        self.started += 1;
        self.order.insert(self.started, key.clone());
        self.windows.insert(key, (self.started, Window { count: 1, resets_at: now + WINDOW_MS }));
    }

    /// Once there are too many, drops those that ended, then the oldest.
    fn prune(&mut self, now: f64) {
        if self.windows.len() <= MAX_ENTRIES {
            return;
        }
        while let Some((_, oldest)) = self.order.first_key_value() {
            let has_ended = self.windows.get(oldest).is_none_or(|(_, window)| window.resets_at <= now);
            if !has_ended && self.windows.len() <= MAX_ENTRIES {
                break;
            }
            let oldest = oldest.clone();
            self.remove(&oldest);
        }
    }
}

impl LoginLimits {
    pub fn is_blocked(&self, address: &str, username: &str, now: f64) -> bool {
        let keys = keys(address, username);
        let mut failures = self.failures.lock().unwrap();
        failures.count(&keys.address, now) >= MAX_FAILURES_PER_ADDRESS
            || failures.count(&keys.username, now) >= MAX_FAILURES_PER_USERNAME
    }

    pub fn record_failure(&self, address: &str, username: &str, now: f64) {
        let keys = keys(address, username);
        let mut failures = self.failures.lock().unwrap();
        failures.add(keys.address, now);
        failures.add(keys.username, now);
        failures.prune(now);
    }

    /// A successful sign-in clears its username's count at that address. The
    /// address's own count stays, so cycling through usernames still runs out.
    pub fn clear(&self, address: &str, username: &str) {
        self.failures.lock().unwrap().remove(&keys(address, username).username);
    }

    pub fn reset(&self) {
        *self.failures.lock().unwrap() = Failures::default();
    }

    pub fn tracked_entries(&self) -> usize {
        self.failures.lock().unwrap().windows.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_ends_and_starts_over() {
        let limit = RateLimit::new(1);
        assert!(!limit.count("192.0.2.1", 0.0).exceeded);
        assert!(limit.count("192.0.2.1", 1.0).exceeded);
        assert!(!limit.count("192.0.2.1", WINDOW_MS).exceeded);
    }

    #[test]
    fn ended_windows_are_dropped_once_there_are_many() {
        let limit = RateLimit::new(1);
        for address in 0..MAX_ENTRIES {
            limit.count(&std::net::Ipv4Addr::from(address as u32).to_string(), 0.0);
        }
        limit.count("192.0.2.1", WINDOW_MS);
        assert_eq!(limit.windows.lock().unwrap().by_address.len(), 1);
    }
}
