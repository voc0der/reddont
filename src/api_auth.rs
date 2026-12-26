//! Who may use the API: only the addresses API_WHITELIST names, loopback unless
//! it's set, so a fresh install never exposes it beyond the host it runs on.
//! Then each request needs an account's key.
use crate::crypto::{base64_url, random_bytes};
use crate::db::User;
use crate::env;
use crate::ip;
use crate::js::parse_int;
use crate::web::Request;
use regex::Regex;
use std::sync::LazyLock;

const USUAL_SOURCES: &str = "127.0.0.1,::1";

/// API_WHITELIST's entries.
pub struct Sources {
    pub configured: bool,
    pub entries: Vec<String>,
}

fn normalize(address: &str) -> &str {
    ip::unmap(address.trim())
}

/// Whether an address is in a range such as "10.0.0.0/8". A malformed one, such
/// as "10.0.0.0/" without a length, matches nothing.
fn is_in_range(address: &str, range: &str) -> bool {
    let Some((network, bits)) = range.split_once('/') else { return false };
    let is_canonical = parse_int(bits).is_some_and(|number| number.to_string() == bits);
    let Some(bits) = bits.parse::<u32>().ok().filter(|_| is_canonical) else { return false };
    let parsed = ip::parse(address).zip(ip::parse(network));
    parsed.is_some_and(|(address, network)| ip::in_network(address, network, bits))
}

impl Sources {
    pub fn read() -> Self {
        let configured = env::trimmed("API_WHITELIST");
        let listed = configured.as_deref().unwrap_or(USUAL_SOURCES);
        let entries = listed.split(',').map(normalize).filter(|entry| !entry.is_empty()).map(String::from).collect();
        Sources { configured: configured.is_some(), entries }
    }

    fn names(&self, words: &[&str]) -> bool {
        self.entries.iter().any(|entry| words.contains(&entry.to_lowercase().as_str()))
    }

    pub fn is_disabled(&self) -> bool {
        self.names(&["off", "none", "disabled", "false"])
    }

    pub fn is_unrestricted(&self) -> bool {
        !self.is_disabled() && self.names(&["*", "all", "any", "0.0.0.0/0", "::/0"])
    }

    pub fn allows(&self, address: &str) -> bool {
        let address = normalize(address);
        if address.is_empty() || self.is_disabled() {
            return false;
        }
        self.is_unrestricted()
            || self.entries.iter().any(|entry| {
                if entry.contains('/') { is_in_range(address, entry) } else { entry.eq_ignore_ascii_case(address) }
            })
    }

    pub fn describe(&self) -> String {
        if self.is_disabled() {
            "disabled".into()
        } else if self.is_unrestricted() {
            "any address (unrestricted)".into()
        } else {
            self.entries.join(", ")
        }
    }
}

pub fn generate_key() -> String {
    format!("reddont_{}", base64_url(&random_bytes::<32>()))
}

/// The key a request came with. Feed readers and shell one-liners that can't
/// set headers send it in the address; those end up in access logs, so headers
/// are better.
pub fn key_of(request: &Request) -> Option<&str> {
    let present = |value: &&str| !value.is_empty();
    let header = request.header("x-api-key").map(str::trim).filter(present);
    let bearer = || {
        let (scheme, token) = request.header("authorization")?.split_once(char::is_whitespace)?;
        let token = token.trim_start();
        (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() && !token.contains(char::is_whitespace))
            .then_some(token)
    };
    let query = || {
        let query = &request.query;
        query.get("api_key").or_else(|| query.get("key"))?.as_str().map(str::trim).filter(present)
    };
    header.or_else(bearer).or_else(query)
}

pub fn user_of(request: &Request, key: &str) -> rusqlite::Result<Option<User>> {
    request.app.db.user_with_api_key(key)
}

/// Keys may come in the address, so anything made from it is cleaned before it
/// reaches a log line or a feed's own link.
pub fn redact_key(url: &str) -> String {
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)([?&](?:api_key|key)=)[^&#]*").expect("the pattern is valid"));
    KEY.replace_all(url, "${1}[redacted]").into_owned()
}
