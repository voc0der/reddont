//! reddont's cookies. Over HTTPS (secure cookies, the default) each name takes
//! the __Host- prefix: a browser then accepts the cookie only from reddont's
//! own host, over HTTPS, for the whole site. A page on another subdomain of the
//! same domain can't set one, so it can't plant its own session, CSRF token or
//! OIDC sign-in in flight (signing a visitor in to an account it controls).
//! REDDONT_DISABLE_SSL=true serves plain HTTP, where browsers refuse prefixed
//! cookies, so the names stay bare there.
use crate::env;
use crate::js::{decode_component, encode_component};
use std::collections::HashMap;
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cookie {
    Auth,
    Csrf,
    OidcState,
    OidcNonce,
    OidcVerifier,
    OidcRedirect,
}

const ALL: [Cookie; 6] =
    [Cookie::Auth, Cookie::Csrf, Cookie::OidcState, Cookie::OidcNonce, Cookie::OidcVerifier, Cookie::OidcRedirect];

/// Whether cookies are marked Secure and carry the prefix.
pub fn secure() -> bool {
    env::var("REDDONT_DISABLE_SSL").as_deref() != Some("true")
}

impl Cookie {
    pub fn name(self) -> String {
        let bare = match self {
            Cookie::Auth => "auth_token",
            Cookie::Csrf => "csrf_token",
            Cookie::OidcState => "oidc_state",
            Cookie::OidcNonce => "oidc_nonce",
            Cookie::OidcVerifier => "oidc_verifier",
            Cookie::OidcRedirect => "oidc_redirect",
        };
        if secure() { format!("__Host-{bare}") } else { bare.to_string() }
    }

    fn is_oidc(self) -> bool {
        !matches!(self, Cookie::Auth | Cookie::Csrf)
    }

    fn attributes(self) -> String {
        // A __Host- cookie has to cover the whole site.
        let path = if self.is_oidc() && !secure() { "/auth/oidc" } else { "/" };
        // The OIDC sign-in in flight is always Secure.
        let secure = if self.is_oidc() || secure() { "; Secure" } else { "" };
        // Lax, so a page opened from another site arrives signed in, including
        // the redirect home from an OIDC provider on another domain, and so the
        // provider's redirect back to the callback carries its cookies. A link
        // brings a Lax cookie along, so GET routes change nothing (signing in
        // and out aside). Changes are POSTs, which need the CSRF cookie, and
        // that one is Strict: a browser never sends it with a request another
        // site starts, so no such request passes the check.
        let same_site = if self == Cookie::Csrf { "Strict" } else { "Lax" };
        format!("; Path={path}; HttpOnly{secure}; SameSite={same_site}")
    }

    /// A Set-Cookie header.
    pub fn set(self, value: &str, max_age: Option<Duration>) -> String {
        let lifetime = max_age.map_or(String::new(), |age| {
            format!("; Max-Age={}; Expires={}", age.as_secs(), httpdate::fmt_http_date(SystemTime::now() + age))
        });
        format!("{}={}{lifetime}{}", self.name(), encode_component(value), self.attributes())
    }

    /// A Set-Cookie header that deletes the cookie.
    pub fn clear(self) -> String {
        format!("{}=; Expires=Thu, 01 Jan 1970 00:00:00 GMT{}", self.name(), self.attributes())
    }
}

/// Only reddont's own cookies, by their current names. Over HTTPS that's the
/// __Host- names: a bare "auth_token" could have been set by another subdomain,
/// so it's ignored.
#[derive(Clone, Debug, Default)]
pub struct Cookies(HashMap<Cookie, String>);

impl Cookies {
    pub fn parse(header: Option<&str>) -> Self {
        let names = ALL.map(|cookie| (cookie.name(), cookie));
        let mut cookies = HashMap::new();
        for pair in header.unwrap_or("").split(';') {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            if let Some((_, cookie)) = names.iter().find(|(known, _)| known == name.trim()) {
                let value = value.trim();
                cookies.insert(*cookie, decode_component(value).unwrap_or_else(|| value.to_string()));
            }
        }
        Cookies(cookies)
    }

    /// The cookie's value, unless it's empty.
    pub fn get(&self, cookie: Cookie) -> Option<&str> {
        self.0.get(&cookie).map(String::as_str).filter(|value| !value.is_empty())
    }
}
