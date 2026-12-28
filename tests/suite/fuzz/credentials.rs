//! The Reddit credentials readers paste into the dashboard. What they paste
//! becomes the Cookie and Authorization headers sent to Reddit, and an app ID
//! becomes a Basic credential, so whatever the input holds, those must be
//! well-formed, with no line break that would start another header, or the
//! input is refused.
use super::{assembled, check};
use crate::support::assert_matches;
use proptest::prelude::*;
use proptest::sample::select;
use reddont::reddit_auth::normalize_input;
use reddont::reddit_oauth::normalize_app_id;

const PIECES: &[&str] = &[
    "Cookie:",
    "cookie: ",
    "Authorization:",
    "Bearer ",
    "bearer\t",
    "reddit_session",
    "token_v2",
    "=",
    ";",
    "; ",
    ":",
    "\"",
    "'",
    "\n",
    "\r\n",
    "\r",
    "\t",
    " ",
    "\0",
    "\x7f",
    "\u{a0}",
    "abc",
    "Z0FB",
    "%0d%0a",
    "Set-Cookie: x=y",
    "name",
    "domain",
];

fn input() -> impl Strategy<Value = String> {
    prop_oneof![assembled(PIECES, 12), "[ -~]{0,60}", "(?s).{0,30}"]
}

/// Header values may hold tabs, but no other control character.
const COOKIE: &str = r"^[A-Za-z0-9._-]+=[^;\x00-\x08\x0A-\x1F\x7F]*(; [A-Za-z0-9._-]+=[^;\x00-\x08\x0A-\x1F\x7F]*)*$";
const BEARER: &str = r"^Bearer [^\s\x00-\x1F\x7F]+$";

#[test]
fn credentials_become_well_formed_headers_or_are_refused() {
    let kind = select(&["auto", "cookie", "reddit_session", "bearer", "bogus", ""][..]);
    let examples = [
        // An Authorization line with another scheme came back without a header;
        // it is now refused.
        ("Authorization:Cookie:\r\nCookie:Cookie:", "auto"),
        ("Authorization: Basic abc\nreddit_session=abc", "auto"),
        // As did a bearer token of nothing but quotes.
        ("''", "bearer"),
    ];
    let examples = examples.map(|(input, kind)| (input.to_string(), kind)).to_vec();
    check("credentials become safe headers", examples, (input(), kind), |(input, kind)| {
        let Ok(Some(credential)) = normalize_input(&input, kind) else { return };
        assert!(credential.cookie.is_some() || credential.authorization.is_some());
        if let Some(cookie) = credential.cookie {
            assert_matches(&cookie, COOKIE);
        }
        if let Some(authorization) = credential.authorization {
            assert_matches(&authorization, BEARER);
        }
    });
}

#[test]
fn an_app_id_is_one_basic_credentials_user_name() {
    let id = prop_oneof![input(), r#"[ "']{0,2}[A-Za-z0-9_:-]{8,42}[ "']{0,2}"#];
    check("app IDs make one credential", vec![], id, |input| {
        // No ":", which would end the user name and start a secret.
        if let Ok(Some(id)) = normalize_app_id(&input) {
            assert_matches(&id, "^[A-Za-z0-9_-]{10,40}$");
        }
    });
}
