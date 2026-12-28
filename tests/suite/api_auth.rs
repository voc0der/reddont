use crate::support::{assert_matches, set_env};
use reddont::api_auth::{Sources, generate_key, redact_key};

/// Checks which addresses API_WHITELIST lets in, and which it doesn't.
#[track_caller]
fn check(whitelist: Option<&str>, allowed: &[&str], refused: &[&str]) {
    match whitelist {
        Some(whitelist) => set_env(&[("API_WHITELIST", whitelist)]),
        None => set_env(&[]),
    }
    let sources = Sources::read();
    for address in allowed {
        assert!(sources.allows(address), "{whitelist:?} refuses {address:?}");
    }
    for address in refused {
        assert!(!sources.allows(address), "{whitelist:?} allows {address:?}");
    }
}

#[test]
fn defaults_to_loopback_only() {
    check(None, &["127.0.0.1", "::1", "::ffff:127.0.0.1"], &["10.2.5.50", ""]);
}

#[test]
fn treats_an_empty_value_as_unset() {
    check(Some("   "), &["127.0.0.1"], &["10.2.5.50"]);
}

#[test]
fn matches_explicit_addresses() {
    // An explicit list replaces the loopback default.
    let allowed = ["10.2.5.50", "::ffff:10.2.5.50", "172.28.17.1"];
    check(Some("10.2.5.50, 172.28.17.1"), &allowed, &["172.28.17.2", "127.0.0.1"]);
}

#[test]
fn matches_ipv4_cidr_ranges() {
    check(Some("172.28.0.0/16,10.2.5.0/24"), &["172.28.17.103", "10.2.5.255"], &["172.29.17.103", "10.2.6.1"]);
}

#[test]
fn matches_ipv6_cidr_ranges() {
    // An IPv4 peer never matches an IPv6 range, or the reverse.
    let refused = ["fe80::1", "2001:db8:2::5", "10.2.5.50"];
    check(Some("fd00::/8,2001:db8:1::/48"), &["fd12:3456::1", "2001:db8:1:2::5"], &refused);
    check(Some("10.2.5.0/24"), &[], &["fd12:3456::1"]);
}

#[test]
fn supports_an_explicit_allow_all_and_an_explicit_off_switch() {
    check(Some("*"), &["8.8.8.8"], &[]);
    check(Some("off"), &[], &["127.0.0.1", "8.8.8.8"]);
}

#[test]
fn rejects_malformed_entries_instead_of_matching_broadly() {
    // "not-an-ip" matches as an exact string only.
    check(Some("10.2.5.0/33,fd00::/129,not-an-ip"), &["not-an-ip"], &["10.2.5.50", "fd00::1"]);
}

#[test]
fn rejects_malformed_prefix_lengths_and_ipv4_networks() {
    let malformed = "10.2.5.0/-1,10.2.5.0/8.5,10.2.5/24,10.2.5.256/24,10.2.x.0/24";
    check(Some(malformed), &[], &["10.2.5.50", "10.2.5.0"]);
    check(Some("10.2.5.0/24"), &[], &["10.2.5", "10.2.5.50.1"]);
}

#[test]
fn treats_a_zero_length_ipv4_prefix_as_every_ipv4_address() {
    check(Some("10.0.0.0/0"), &["203.0.113.9"], &["fd00::1"]);
}

#[test]
fn parses_full_zoned_and_ipv4_embedded_ipv6_forms() {
    let allowed = [
        "fe80::1%eth0",
        "64:ff9b::192.0.2.33",
        "2001:db8:0:0:0:0:192.0.2.33",
        "2001:0db8:0000:0000:0000:0000:0000:0001",
    ];
    check(Some("fe80::/64,64:ff9b::/96,2001:db8::/32"), &allowed, &["2001:db9:0:0:0:0:192.0.2.33"]);
}

#[test]
fn rejects_malformed_ipv6_addresses_instead_of_matching_their_prefix() {
    let malformed = [
        "2001:db8::1::2",
        "2001:db8:1:2:3:4:5:6:7",
        "2001:db8:1:2:3:4:5",
        "2001:db8::zzzz",
        "2001:db8::12345",
        "2001:db8::192.0.2.999",
    ];
    check(Some("2001:db8::/32"), &[], &malformed);
}

#[test]
fn scrubs_keys_from_urls_without_touching_the_rest() {
    let feed = "/api/v1/r/x/new.rss";
    assert_eq!(redact_key(&format!("{feed}?api_key=reddont_secret")), format!("{feed}?api_key=[redacted]"));
    assert_eq!(redact_key("/api/v1/x?limit=5&key=reddont_secret&raw=1"), "/api/v1/x?limit=5&key=[redacted]&raw=1");
    assert_eq!(redact_key(feed), feed);
}

#[test]
fn reports_the_effective_default() {
    set_env(&[]);
    let sources = Sources::read();
    assert!(!sources.configured && !sources.is_disabled() && !sources.is_unrestricted());
    assert_eq!(sources.describe(), "127.0.0.1, ::1");
}

#[test]
fn reports_unrestricted_and_disabled_states() {
    set_env(&[("API_WHITELIST", "*")]);
    assert!(Sources::read().is_unrestricted());
    assert_eq!(Sources::read().describe(), "any address (unrestricted)");
    set_env(&[("API_WHITELIST", "none")]);
    assert!(Sources::read().is_disabled());
    assert_eq!(Sources::read().describe(), "disabled");
}

#[test]
fn produces_distinct_prefixed_high_entropy_keys() {
    let key = generate_key();
    assert_ne!(key, generate_key());
    assert!(key.len() >= 48);
    assert_matches(&key, "^reddont_[A-Za-z0-9_-]+$");
}
