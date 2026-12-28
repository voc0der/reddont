//! Which source addresses reach the API. API_WHITELIST is the only thing between
//! a network and the API key check, so an address it doesn't list must never
//! pass, whatever else the list holds and however the socket writes the address.
use super::check;
use crate::support::set_env;
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::sample::select;
use reddont::api_auth::Sources;
use std::net::IpAddr;

fn ipv4() -> impl Strategy<Value = String> {
    let octet = prop_oneof![select(&[0u8, 10, 127, 255][..]), any::<u8>()];
    vec(octet, 4).prop_map(|octets| octets.iter().map(u8::to_string).collect::<Vec<_>>().join("."))
}

/// IPv6 outside the IPv4-mapped range, which the whitelist reads as IPv4.
fn ipv6() -> impl Strategy<Value = String> {
    let first = select(&[0x2001u16, 0x2a00, 0xfc00, 0xfd12, 0xfe80][..]);
    let rest = vec(prop_oneof![Just(0u16), any::<u16>()], 7);
    (first, rest, any::<bool>(), any::<bool>()).prop_map(|(first, rest, is_short, is_upper)| {
        let groups: Vec<u16> = [first].into_iter().chain(rest).collect();
        let text = if is_short {
            std::net::Ipv6Addr::from(<[u16; 8]>::try_from(groups).unwrap()).to_string()
        } else {
            groups.iter().map(|group| format!("{group:x}")).collect::<Vec<_>>().join(":")
        };
        if is_upper { text.to_uppercase() } else { text }
    })
}

/// As sockets write addresses: a dual-stack one reports an IPv4 peer as IPv6.
fn address() -> impl Strategy<Value = String> {
    let mapped =
        (select(&["::ffff:", "::FFFF:"][..]), ipv4()).prop_map(|(prefix, address)| format!("{prefix}{address}"));
    prop_oneof![ipv4(), ipv6(), mapped]
}

/// Prefix lengths, well-formed and not: an empty one, signs, leading zeros,
/// spaces, hex and exponents, and lengths past the family's.
fn prefix() -> impl Strategy<Value = String> {
    let malformed = ["", "-1", "08", "024", " 8", "8 ", "0x8", "1e1", "33", "129", "8/9", "+8", "8.0"];
    prop_oneof![(0..=128).prop_map(|length: i32| length.to_string()), select(malformed.to_vec()).prop_map(String::from)]
}

fn list() -> impl Strategy<Value = String> {
    let range = (prop_oneof![ipv4(), ipv6()], prefix()).prop_map(|(network, length)| format!("{network}/{length}"));
    vec(prop_oneof![address(), range], 1..=5).prop_map(|entries| entries.join(", "))
}

/// The address as compared: a dual-stack socket's IPv4-mapped form is IPv4.
fn plain(address: &str) -> String {
    let address = address.to_lowercase();
    address.strip_prefix("::ffff:").map(String::from).unwrap_or(address)
}

/// An address's bits, and how many its family has.
fn bits(address: &str) -> Option<(u128, u32)> {
    Some(match address.parse().ok()? {
        IpAddr::V4(address) => (address.to_bits().into(), 32),
        IpAddr::V6(address) => (address.to_bits(), 128),
    })
}

/// Whether a well-formed entry lists the address, worked out bit by bit. A
/// malformed entry lists nothing.
fn lists(entry: &str, address: &str) -> bool {
    let (entry, address) = (entry.trim(), plain(address));
    // Any address, in both families.
    if ["0.0.0.0/0", "::/0"].contains(&entry) {
        return true;
    }
    let Some((network, length)) = entry.split_once('/') else { return plain(entry) == address };
    // Only as plain digits: no sign, space or leading zero.
    let plain_length = length.parse::<u32>().ok().filter(|parsed| parsed.to_string() == length);
    let Some(length) = plain_length else { return false };
    let (Some((network, size)), Some((address, address_size))) = (bits(network), bits(&address)) else { return false };
    let is_same = |shift: u32| address.checked_shr(shift).unwrap_or(0) == network.checked_shr(shift).unwrap_or(0);
    size == address_size && length <= size && is_same(size - length)
}

fn is_allowed(whitelist: &str, address: &str) -> bool {
    set_env(&[("API_WHITELIST", whitelist)]);
    Sources::read().allows(address)
}

#[test]
fn only_an_address_that_a_well_formed_entry_lists_gets_through() {
    // An empty prefix length was read as /0 and let every address through.
    let examples = [("10.0.0.0/", "8.8.8.8"), ("2001:db8::/", "2a00::1")];
    let examples = examples.map(|(whitelist, address)| (whitelist.into(), address.into())).to_vec();
    check("whitelisted addresses are listed", examples, (list(), address()), |(whitelist, address)| {
        assert!(!is_allowed(&whitelist, &address) || whitelist.split(',').any(|entry| lists(entry, &address)));
    });
}

#[test]
fn every_address_a_well_formed_range_lists_gets_through() {
    let network = prop_oneof![ipv4(), ipv6()];
    // Most often an address near the network's, which the longer prefixes list too.
    let nearby = (network, 0..=128u32, any::<u128>()).prop_map(|(network, length, noise)| {
        let (start, size) = bits(&network).unwrap();
        let length = length.min(size);
        let changed = start ^ noise.checked_shr(128 - size + length).unwrap_or(0);
        let address = if size == 32 { IpAddr::V4((changed as u32).into()) } else { IpAddr::V6(changed.into()) };
        (format!("{network}/{length}"), address.to_string())
    });
    check("listed addresses are whitelisted", vec![], nearby, |(range, address)| {
        assert!(lists(&range, &address));
        assert!(is_allowed(&range, &address));
    });
}
