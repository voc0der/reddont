use crate::app::App;
use crate::cookies::{Cookie, Cookies};
use crate::ip::unmap;
use crate::js::decode_component;
use crate::utils::first_text;
use crate::views::{Page, ViewQuery};
use crate::web::{Halt, Reply};
use axum::http::{HeaderMap, Method, Uri};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// A request, as the routes see it.
pub struct Request {
    pub app: Arc<App>,
    pub method: Method,
    /// The path and query, as sent.
    pub url: String,
    /// Each parameter's text, or a list for one given more than once.
    pub query: Value,
    pub headers: HeaderMap,
    /// The address at the other end of the connection.
    pub peer: String,
    pub cookies: Cookies,
    /// The token forms on this page carry.
    pub csrf: String,
    /// A posted form's fields or a JSON body, or null.
    pub body: Value,
    set_cookies: Mutex<Vec<String>>,
}

/// Decodes a form or query string. A repeated field is a list, and so is one
/// named the way some frameworks name lists: "name[]".
pub fn parse_form(text: &[u8]) -> Value {
    let mut fields = Map::new();
    for (name, value) in form_urlencoded::parse(text) {
        let value = Value::String(value.into_owned());
        let list = name.split_once('[').filter(|(name, rest)| !name.is_empty() && rest.ends_with(']'));
        let name = list.map_or(name.as_ref(), |(name, _)| name);
        match fields.get_mut(name) {
            None => {
                let value = if list.is_some() { Value::Array(vec![value]) } else { value };
                fields.insert(name.into(), value);
            }
            Some(Value::Array(values)) => values.push(value),
            Some(first) => *first = Value::Array(vec![first.take(), value]),
        }
    }
    Value::Object(fields)
}

impl Request {
    pub fn new(app: Arc<App>, method: Method, uri: &Uri, headers: HeaderMap, peer: String) -> Self {
        let cookies = headers.get("cookie").and_then(|cookies| cookies.to_str().ok());
        Request {
            app,
            method,
            url: uri.path_and_query().map_or("/", |url| url.as_str()).to_string(),
            query: parse_form(uri.query().unwrap_or("").as_bytes()),
            cookies: Cookies::parse(cookies),
            headers,
            peer: unmap(&peer).to_string(),
            csrf: String::new(),
            body: Value::Null,
            set_cookies: Mutex::default(),
        }
    }

    pub fn path(&self) -> &str {
        self.url.split('?').next().unwrap_or("/")
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    /// A header's value with each byte as one character. Usernames a proxy
    /// sends have always been read this way, so one outside ASCII still finds
    /// its account.
    pub fn header_bytes(&self, name: &str) -> Option<String> {
        let values: Vec<String> = self
            .headers
            .get_all(name)
            .iter()
            .map(|value| value.as_bytes().iter().map(|&byte| char::from(byte)).collect())
            .collect();
        Some(values.join(", ")).filter(|text| !text.is_empty())
    }

    /// A query parameter, unless it's empty.
    pub fn param(&self, name: &str) -> Option<&str> {
        first_text(&self.query, name).filter(|value| !value.is_empty())
    }

    /// A posted field's text; "" when there is none.
    pub fn field(&self, name: &str) -> &str {
        self.body.get(name).and_then(Value::as_str).unwrap_or("")
    }

    /// A posted field's text, unless there is none. For passwords, so that an
    /// empty one is never hashed or checked.
    pub fn filled(&self, name: &str) -> Option<&str> {
        self.body.get(name)?.as_str().filter(|text| !text.is_empty())
    }

    /// Whether a posted checkbox is checked.
    pub fn is_checked(&self, name: &str) -> bool {
        self.field(name) == "1"
    }

    /// Whether a script asked, which shows the answer in place.
    pub fn wants_json(&self) -> bool {
        self.header("accept") == Some("application/json")
    }

    /// The client's own address, past any trusted proxies.
    pub fn client_address(&self) -> String {
        let forwarded = self.header_bytes("x-forwarded-for");
        self.app.trusted_proxies.client_address(&self.peer, forwarded.as_deref())
    }

    /// Whether the browser's connection, perhaps to a trusted proxy, is HTTPS.
    pub fn is_secure(&self) -> bool {
        let forwarded = || {
            let protocol = self.header("x-forwarded-proto").filter(|_| self.app.trusted_proxies.trusts(&self.peer))?;
            Some(protocol.split(',').next()?.trim() == "https")
        };
        self.app.is_tls || forwarded().unwrap_or(false)
    }

    /// Adds a Set-Cookie header to the response, whatever that turns out to be.
    pub fn set_cookie(&self, header: String) {
        self.set_cookies.lock().unwrap().push(header);
    }

    pub fn clear_cookie(&self, cookie: Cookie) {
        self.set_cookie(cookie.clear());
    }

    pub fn take_cookies(&self) -> Vec<String> {
        std::mem::take(&mut *self.set_cookies.lock().unwrap())
    }

    /// The view and sort links on the page keep.
    pub fn view_query(&self) -> ViewQuery {
        let text = |name| self.param(name).map(String::from);
        ViewQuery { view: text("view"), sort: text("sort"), t: text("t") }
    }

    /// A page for someone who isn't signed in.
    pub fn page(&self) -> Page {
        Page {
            assets: self.app.assets.clone(),
            theme: self.app.theme.clone(),
            csrf: self.csrf.clone(),
            user: None,
            query: ViewQuery::default(),
            can_write: false,
            proxy_media: self.app.media.is_some(),
            account: None,
            subscriptions: Vec::new(),
            saved: HashSet::new(),
        }
    }
}

/// Part of a path, decoded.
pub fn decode_path(part: &str) -> Result<String, Halt> {
    decode_component(part).ok_or_else(|| Reply::error(400, "Bad Request").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_repeated_field_is_a_list() {
        assert_eq!(parse_form(b"a=1&b=x+y%21&a=2&c&a=3"), json!({ "a": ["1", "2", "3"], "b": "x y!", "c": "" }));
        assert_eq!(parse_form(b"d[]=1&d=2&e[x]=3"), json!({ "d": ["1", "2"], "e": ["3"] }));
        assert_eq!(parse_form(b""), json!({}));
    }
}
