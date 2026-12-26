//! Addresses and ranges, as the proxy and API allowlists write them.
use std::net::{IpAddr, Ipv6Addr};

/// An IPv4 address mapped into IPv6 (::ffff:10.2.5.50) is how a dual-stack
/// listener reports plain IPv4 peers; those compare as IPv4.
pub fn unmap(text: &str) -> &str {
    match text.get(..7) {
        Some(prefix) if prefix.eq_ignore_ascii_case("::ffff:") => &text[7..],
        _ => text,
    }
}

/// Reads an address strictly, ignoring an IPv6 zone ("fe80::1%eth0").
pub fn parse(text: &str) -> Option<IpAddr> {
    let address = text.split('%').next().unwrap_or(text);
    if text.contains('%') && !address.contains(':') {
        return None;
    }
    address.parse().ok()
}

pub fn is_loopback(ip: &str) -> bool {
    ip == "127.0.0.1" || ip == "::1"
}

pub fn in_network(address: IpAddr, network: IpAddr, bits: u32) -> bool {
    match (address, network) {
        (IpAddr::V4(address), IpAddr::V4(network)) if bits <= 32 => {
            let shift = 32 - bits;
            u32::from(address).checked_shr(shift) == u32::from(network).checked_shr(shift)
        }
        (IpAddr::V6(address), IpAddr::V6(network)) if bits <= 128 => {
            let shift = 128 - bits;
            u128::from(address).checked_shr(shift) == u128::from(network).checked_shr(shift)
        }
        _ => false,
    }
}

/// The address a client's requests are counted under. An IPv6 client has a
/// whole subnet to send from, so it counts by its /56.
pub fn rate_limit_key(ip: &str) -> String {
    match parse(ip) {
        Some(IpAddr::V6(address)) => match address.to_ipv4_mapped() {
            Some(address) => address.to_string(),
            None => format!("{}/56", Ipv6Addr::from(u128::from(address) >> 72 << 72)),
        },
        _ => ip.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ipv6_addresses_have_zones() {
        assert_eq!(parse("fe80::1%eth0"), "fe80::1".parse().ok());
        assert_eq!(parse("10.0.0.1%eth0"), None);
    }

    #[test]
    fn an_address_is_in_networks_of_its_own_kind() {
        let [v4, v6]: [IpAddr; 2] = ["10.2.5.50", "2001:db8::1"].map(|address| address.parse().unwrap());
        assert!(in_network(v4, "10.2.0.0".parse().unwrap(), 16));
        assert!(!in_network(v4, "10.3.0.0".parse().unwrap(), 16));
        assert!(in_network(v6, "2001:db8::".parse().unwrap(), 32));
        assert!(!in_network(v4, "::".parse().unwrap(), 0));
    }
}
