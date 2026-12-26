//! Which peers' forwarded headers (X-Forwarded-For, X-Forwarded-Proto) count.
//!
//! They count only from a trusted proxy: one in REVERSE_PROXY_WHITELIST.
//! Without the list, OIDC and header login still trust a proxy on loopback or a
//! private network, where a Docker or LAN proxy sits, but never whoever
//! connects: a client could then name its own address, and with it its own
//! rate-limit and sign-in budgets.
use crate::env::{self, split_csv};
use crate::ip;
use std::net::IpAddr;

pub const PRIVATE_NETWORKS: [&str; 3] = ["loopback", "linklocal", "uniquelocal"];

/// The trusted proxies' names, addresses and ranges, or None when forwarded
/// headers are all ignored.
pub fn trust_proxy_setting(oidc_enabled: bool) -> Option<Vec<String>> {
    let listed = split_csv(&env::var("REVERSE_PROXY_WHITELIST").unwrap_or_default());
    if !listed.is_empty() {
        return Some(listed);
    }
    if env::non_empty("REMOTE_HEADER_LOGIN").is_some() || oidc_enabled {
        return Some(PRIVATE_NETWORKS.map(String::from).to_vec());
    }
    None
}

/// Compiled trusted networks.
#[derive(Clone, Debug, Default)]
pub struct TrustedProxies(Vec<(IpAddr, u32)>);

impl TrustedProxies {
    pub fn compile(entries: &[String]) -> Result<Self, String> {
        let mut networks = Vec::new();
        for entry in entries {
            let ranges: &[&str] = match entry.as_str() {
                "loopback" => &["127.0.0.1/8", "::1/128"],
                "linklocal" => &["169.254.0.0/16", "fe80::/10"],
                "uniquelocal" => &["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "fc00::/7"],
                entry => &[entry],
            };
            for range in ranges {
                networks.push(parse_range(range)?);
            }
        }
        Ok(TrustedProxies(networks))
    }

    pub fn trusts(&self, address: &str) -> bool {
        let Some(address) = ip::parse(address) else { return false };
        let mapped = match address {
            IpAddr::V6(address) => address.to_ipv4_mapped().map(IpAddr::V4),
            IpAddr::V4(_) => None,
        };
        self.0.iter().any(|(network, bits)| {
            ip::in_network(address, *network, *bits)
                || mapped.is_some_and(|mapped| ip::in_network(mapped, *network, *bits))
        })
    }

    /// The client's own address: the nearest one to reddont that isn't a
    /// trusted proxy's, or the farthest one named when all of them are.
    pub fn client_address(&self, peer: &str, forwarded_for: Option<&str>) -> String {
        let mut client = peer.to_string();
        let forwarded = forwarded_for.unwrap_or("");
        let mut hops = forwarded.split(',').map(str::trim).filter(|hop| !hop.is_empty()).rev();
        while self.trusts(&client) {
            match hops.next() {
                Some(hop) => client = hop.to_string(),
                None => break,
            }
        }
        client
    }
}

fn parse_range(range: &str) -> Result<(IpAddr, u32), String> {
    let (address, bits) = range.rsplit_once('/').map_or((range, None), |(address, bits)| (address, Some(bits)));
    let mut address = ip::parse(address).ok_or_else(|| format!("invalid IP address: {address}"))?;
    let mut widest = if address.is_ipv4() { 32 } else { 128 };
    let mut bits = match bits {
        None => widest,
        Some(bits) => match (bits.parse::<u32>(), bits.parse::<std::net::Ipv4Addr>()) {
            (Ok(bits), _) => bits,
            // 10.0.0.0/255.0.0.0
            (_, Ok(mask)) if address.is_ipv4() && u32::from(mask).leading_ones() == u32::from(mask).count_ones() => {
                u32::from(mask).leading_ones()
            }
            _ => return Err(format!("invalid range on address: {range}")),
        },
    };
    if let IpAddr::V6(v6) = address
        && let (Some(v4), true) = (v6.to_ipv4_mapped(), (96..=128).contains(&bits))
    {
        (address, bits, widest) = (IpAddr::V4(v4), bits - 96, 32);
    }
    if bits == 0 || bits > widest {
        return Err(format!("invalid range on address: {range}"));
    }
    Ok((address, bits))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_have_a_prefix_or_a_netmask() {
        for (range, read) in [
            ("10.0.0.0/8", Some(("10.0.0.0", 8))),
            ("10.0.0.0/255.0.0.0", Some(("10.0.0.0", 8))),
            ("::ffff:10.0.0.0/104", Some(("10.0.0.0", 8))),
            ("2001:db8::/32", Some(("2001:db8::", 32))),
            ("192.0.2.1", Some(("192.0.2.1", 32))),
            ("10.0.0.0/255.0.255.0", None),
            ("2001:db8::/255.0.0.0", None),
            ("10.0.0.0/0", None),
            ("10.0.0.0/33", None),
            ("proxy.example", None),
        ] {
            let read = read.map(|(address, bits)| (address.parse().unwrap(), bits));
            assert_eq!(parse_range(range).ok(), read, "{range}");
        }
    }
}
