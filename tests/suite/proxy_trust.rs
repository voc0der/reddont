use crate::support::set_env;
use reddont::proxy_trust::{TrustedProxies, trust_proxy_setting};

/// The address a request counts as from `peer`, which says the client is at
/// 198.51.100.7.
fn client_address(setting: &Option<Vec<String>>, peer: &str) -> String {
    let proxies = TrustedProxies::compile(setting.as_deref().unwrap_or_default()).unwrap();
    proxies.client_address(peer, Some("198.51.100.7"))
}

#[test]
fn forwarded_headers_count_only_from_the_listed_proxies_when_the_whitelist_is_set() {
    set_env(&[("REVERSE_PROXY_WHITELIST", " 172.30.0.2, ,10.1.0.0/16 ")]);
    let setting = trust_proxy_setting(false);
    assert_eq!(setting, Some(vec!["172.30.0.2".into(), "10.1.0.0/16".into()]));
    assert_eq!(client_address(&setting, "172.30.0.2"), "198.51.100.7");
    assert_eq!(client_address(&setting, "10.1.2.3"), "198.51.100.7");
    for peer in ["172.30.0.3", "127.0.0.1", "203.0.113.10"] {
        assert_eq!(client_address(&setting, peer), peer);
    }
}

#[test]
fn forwarded_headers_count_from_private_networks_for_oidc_and_header_login_without_a_list() {
    set_env(&[("REMOTE_HEADER_LOGIN", "true")]);
    let header_login = trust_proxy_setting(false);
    set_env(&[]);
    for setting in [header_login, trust_proxy_setting(true)] {
        for peer in ["127.0.0.1", "::1", "172.18.0.2", "10.0.0.5", "192.168.1.20", "fd00::2", "169.254.1.1"] {
            assert_eq!(client_address(&setting, peer), "198.51.100.7", "{peer}");
        }
        // Anyone else who connects names only themselves.
        for peer in ["203.0.113.10", "8.8.8.8", "2001:db8::1"] {
            assert_eq!(client_address(&setting, peer), peer);
        }
    }
}

#[test]
fn forwarded_headers_count_from_no_one_otherwise() {
    set_env(&[]);
    assert_eq!(trust_proxy_setting(false), None);
    set_env(&[("REVERSE_PROXY_WHITELIST", " , ")]);
    assert_eq!(trust_proxy_setting(false), None);
    assert_eq!(client_address(&None, "127.0.0.1"), "127.0.0.1");
}
