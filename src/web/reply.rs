use crate::utils::reddit_feed::escape_xml;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use bytes::Bytes;
use maud::Html;
use serde_json::Value;

/// A whole response, before it's sent.
#[derive(Clone, Debug)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

/// Why a request ended early: with a reply of its own, such as a redirect to
/// the sign-in page, or with an error to log.
#[derive(Debug)]
pub enum Halt {
    Reply(Box<Reply>),
    Failed(String),
}

pub type Outcome = Result<Reply, Halt>;

impl Halt {
    /// Changes the reply, if that's what ended the request.
    pub fn map(self, change: impl FnOnce(Reply) -> Reply) -> Self {
        match self {
            Halt::Reply(reply) => change(*reply).into(),
            failed => failed,
        }
    }
}

impl From<Reply> for Halt {
    fn from(reply: Reply) -> Self {
        Halt::Reply(Box::new(reply))
    }
}

impl<E: std::error::Error> From<E> for Halt {
    fn from(error: E) -> Self {
        Halt::Failed(error.to_string())
    }
}

fn status_code(status: u16) -> StatusCode {
    StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

/// An address as a Location header can hold it. Escapes already in it stay.
fn encode_url(url: &str) -> String {
    let bytes = url.as_bytes();
    let mut encoded = String::with_capacity(url.len());
    for (index, &byte) in bytes.iter().enumerate() {
        let is_escape =
            byte == b'%' && bytes.get(index + 1..index + 3).is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit));
        let is_plain =
            matches!(byte, b'!' | b'#'..=b'$' | b'&'..=b';' | b'=' | b'?'..=b'_' | b'a'..=b'z' | b'|' | b'~');
        if is_escape || is_plain {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

impl Reply {
    fn new(status: u16, content_type: &'static str, body: impl Into<Bytes>) -> Self {
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        Reply { status: status_code(status), headers, body: body.into() }
    }

    pub fn page(markup: Html) -> Self {
        Self::new(200, "text/html; charset=utf-8", markup.into_string())
    }

    pub fn text(status: u16, text: impl Into<String>) -> Self {
        Self::new(status, "text/plain; charset=utf-8", text.into())
    }

    pub fn json(value: &Value) -> Self {
        Self::new(200, "application/json; charset=utf-8", value.to_string())
    }

    /// An Atom feed. Readers ask again each time, so it's never stored.
    pub fn feed(xml: String) -> Self {
        Self::new(200, "application/atom+xml; charset=utf-8", xml).not_stored()
    }

    pub fn redirect(location: &str) -> Self {
        Self::sent_on(302, "Found", location)
    }

    /// Sends the browser from a form it posted to a page to read.
    pub fn see_other(location: &str) -> Self {
        Self::sent_on(303, "See Other", location)
    }

    fn sent_on(status: u16, name: &str, location: &str) -> Self {
        let location = encode_url(location);
        Self::text(status, format!("{name}. Redirecting to {location}")).with_header(header::LOCATION, &location)
    }

    /// A plain error page, for what no page of reddont's own covers.
    pub fn error(status: u16, message: &str) -> Self {
        let body = format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Error</title>\n</head>\n<body>\n<pre>{}</pre>\n</body>\n</html>\n",
            escape_xml(message)
        );
        Self::new(status, "text/html; charset=utf-8", body)
            .with_header(header::CONTENT_SECURITY_POLICY, "default-src 'none'")
    }

    pub fn not_found(method: &str, path: &str) -> Self {
        Self::error(404, &format!("Cannot {method} {}", encode_url(path)))
    }

    pub fn empty() -> Self {
        Reply { status: StatusCode::NO_CONTENT, headers: HeaderMap::new(), body: Bytes::new() }
    }

    pub fn with_status(mut self, status: u16) -> Self {
        self.status = status_code(status);
        self
    }

    /// Sets a header. A value that can't be one is left out.
    pub fn with_header(mut self, name: HeaderName, value: &str) -> Self {
        if let Ok(value) = HeaderValue::from_str(value) {
            self.headers.insert(name, value);
        }
        self
    }

    pub fn not_stored(self) -> Self {
        self.with_header(header::CACHE_CONTROL, "no-store")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_location_cannot_break_out_of_its_header() {
        assert_eq!(encode_url("/r/a?q=caf\u{e9} \"x\"\r\n<b>"), "/r/a?q=caf%C3%A9%20%22x%22%0D%0A%3Cb%3E");
        assert_eq!(encode_url("/a%20b%zz#c"), "/a%20b%25zz#c");
    }

    #[test]
    fn an_error_page_escapes_what_was_asked_for() {
        let reply = Reply::not_found("GET", "/<script>&'");
        let body = String::from_utf8(reply.body.to_vec()).unwrap();
        assert!(body.contains("<pre>Cannot GET /%3Cscript%3E&amp;"), "{body}");
        assert_eq!(reply.headers[header::CONTENT_SECURITY_POLICY], "default-src 'none'");
    }

    #[test]
    fn a_value_that_cannot_be_a_header_is_left_out() {
        let reply = Reply::text(200, "").with_header(header::CACHE_CONTROL, "a\r\nSet-Cookie: b");
        assert!(!reply.headers.contains_key(header::CACHE_CONTROL));
    }
}
