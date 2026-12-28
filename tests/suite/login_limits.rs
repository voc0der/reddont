use reddont::limits::{LoginLimits, MAX_ENTRIES, MAX_FAILURES_PER_ADDRESS, MAX_FAILURES_PER_USERNAME, WINDOW_MS};

const START: f64 = 1_000_000.0;
const HERE: &str = "198.51.100.7";
const ELSEWHERE: &str = "203.0.113.10";

fn fail(limits: &LoginLimits, times: u32, address: &str, username: &str, now: f64) {
    (0..times).for_each(|_| limits.record_failure(address, username, now));
}

#[test]
fn block_a_username_at_an_address_after_ten() {
    let limits = LoginLimits::default();
    fail(&limits, MAX_FAILURES_PER_USERNAME - 1, HERE, "owner", START);
    assert!(!limits.is_blocked(HERE, "owner", START));
    fail(&limits, 1, HERE, "owner", START);
    assert!(limits.is_blocked(HERE, "owner", START));

    // Only that username, and only from that address.
    assert!(!limits.is_blocked(HERE, "reader", START));
    assert!(!limits.is_blocked(HERE, "Owner", START));
    assert!(!limits.is_blocked(ELSEWHERE, "owner", START));
}

#[test]
fn block_an_address_after_thirty_whatever_the_usernames() {
    let limits = LoginLimits::default();
    for number in 1..MAX_FAILURES_PER_ADDRESS {
        fail(&limits, 1, HERE, &format!("user-{number}"), START);
    }
    assert!(!limits.is_blocked(HERE, "owner", START));
    fail(&limits, 1, HERE, "another", START);
    assert!(limits.is_blocked(HERE, "owner", START));
    assert!(!limits.is_blocked(ELSEWHERE, "owner", START));
}

#[test]
fn count_for_fifteen_minutes_from_the_first() {
    let limits = LoginLimits::default();
    fail(&limits, MAX_FAILURES_PER_USERNAME, HERE, "owner", START);
    assert!(limits.is_blocked(HERE, "owner", START + WINDOW_MS - 1.0));
    assert!(!limits.is_blocked(HERE, "owner", START + WINDOW_MS));

    // A new window starts with the next failure.
    fail(&limits, MAX_FAILURES_PER_USERNAME - 1, HERE, "owner", START + WINDOW_MS);
    assert!(!limits.is_blocked(HERE, "owner", START + WINDOW_MS));
}

#[test]
fn a_success_clears_its_usernames_count_but_not_the_addresss() {
    let limits = LoginLimits::default();
    let near_limit = MAX_FAILURES_PER_USERNAME - 1;
    fail(&limits, near_limit, HERE, "owner", START);
    limits.clear(HERE, "owner");
    fail(&limits, near_limit, HERE, "owner", START);
    assert!(!limits.is_blocked(HERE, "owner", START));

    // The address has all of them.
    fail(&limits, MAX_FAILURES_PER_ADDRESS - 2 * near_limit - 1, HERE, "reader-1", START);
    assert!(!limits.is_blocked(HERE, "reader-2", START));
    fail(&limits, 1, HERE, "reader-3", START);
    assert!(limits.is_blocked(HERE, "reader-2", START));
}

#[test]
fn count_an_ipv6_client_by_its_56() {
    let limits = LoginLimits::default();
    fail(&limits, MAX_FAILURES_PER_USERNAME, "2001:db8:abcd:1201::1", "owner", START);
    assert!(limits.is_blocked("2001:db8:abcd:12ff::99", "owner", START));
    assert!(!limits.is_blocked("2001:db8:abcd:1300::1", "owner", START));

    fail(&limits, MAX_FAILURES_PER_USERNAME, "::ffff:198.51.100.7", "reader", START);
    assert!(limits.is_blocked(HERE, "reader", START));
}

#[test]
fn tell_long_usernames_apart_by_their_first_256_characters() {
    let limits = LoginLimits::default();
    let long = "a".repeat(10000);
    fail(&limits, MAX_FAILURES_PER_USERNAME, HERE, &format!("{long}x"), START);
    assert!(limits.is_blocked(HERE, &format!("{long}y"), START));
    assert!(!limits.is_blocked(HERE, &"a".repeat(255), START));
}

#[test]
fn keep_a_bounded_number_of_counts_dropping_the_oldest_first() {
    let limits = LoginLimits::default();
    fail(&limits, MAX_FAILURES_PER_USERNAME, HERE, "owner", START);
    let address = |number: usize| format!("10.{}.{}.{}", (number >> 16) & 255, (number >> 8) & 255, number & 255);
    (0..MAX_ENTRIES).for_each(|number| limits.record_failure(&address(number), "guess", START + 1.0));
    assert!(limits.tracked_entries() <= MAX_ENTRIES);
    assert!(!limits.is_blocked(HERE, "owner", START + 1.0));

    // Once full, every expired window goes at once.
    limits.reset();
    (0..MAX_ENTRIES / 2).for_each(|number| limits.record_failure(&address(number), "guess", START));
    assert_eq!(limits.tracked_entries(), MAX_ENTRIES);
    fail(&limits, MAX_FAILURES_PER_USERNAME, HERE, "owner", START + WINDOW_MS);
    assert_eq!(limits.tracked_entries(), 2);
    assert!(limits.is_blocked(HERE, "owner", START + WINDOW_MS));
}
