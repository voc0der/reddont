//! Where reddont sends a browser. Login and its error pages redirect to a path
//! taken from the request (?redirect=, the page that failed), so the path must
//! keep the browser on this site however it is written.
use super::{assembled, check};
use proptest::collection::vec;
use proptest::option;
use proptest::prelude::*;
use reddont::utils::safe_redirect::{FALLBACK, safe_redirect_target};
use url::Url;

/// What changes how an address is read: slashes and backslashes, dot segments
/// plain and encoded, the tabs and line breaks that parsers drop, and hosts.
const PIECES: &[&str] = &[
    "/",
    "//",
    "\\",
    ".",
    "..",
    "%2e",
    "%2E",
    "%2e%2e",
    "%2f",
    "%5c",
    "\t",
    "\n",
    "\r",
    " ",
    "@",
    ":",
    "?",
    "#",
    "evil.com",
    "r",
    "test",
    "login",
    "%00",
    "\0",
    "https:",
    "javascript:",
];

fn target_of(value: &str) -> String {
    safe_redirect_target(Some(value), FALLBACK)
}

#[test]
fn a_browser_is_sent_only_to_a_path_on_this_site() {
    let value = prop_oneof![assembled(PIECES, 8), "[ -~]{0,40}", "/(?s).{0,20}"];
    let examples = [
        // Dot segments resolved these into "//evil.com", another host.
        "/a/..//evil.com",
        "/%2e%2e//evil.com",
        "/.//evil.com",
        // The parser drops the tab, and "//[" names no host it can read.
        "/\t/[",
    ];
    let examples = examples.map(String::from).to_vec();
    // A page at this origin, as a browser reads a Location header on it.
    let site = Url::parse("https://reddont.example").unwrap();
    check("redirect targets stay on the site", examples, value, |value| {
        let target = target_of(&value);
        // A Location header can carry no control characters.
        assert!(target.starts_with('/') && !target.contains(|char: char| char.is_ascii_control()), "{target:?}");
        assert_eq!(site.join(&target).unwrap().origin(), site.origin(), "{target:?}");
    });
}

#[test]
fn an_ordinary_path_keeps_its_query_and_fragment() {
    let parts =
        (vec("[A-Za-z0-9_-]{1,8}", 1..=4), option::of("[a-z]{1,5}=[a-z0-9]{0,5}"), option::of("[a-z0-9-]{1,8}"));
    check("ordinary paths survive", vec![], parts, |(segments, query, fragment)| {
        let query = query.map_or(String::new(), |query| format!("?{query}"));
        let fragment = fragment.map_or(String::new(), |fragment| format!("#{fragment}"));
        let path = format!("/{}{query}{fragment}", segments.join("/"));
        assert_eq!(target_of(&path), path);
    });
}
