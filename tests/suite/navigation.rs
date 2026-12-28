//! App icons, the phone drawer and the subscriptions page.
use crate::render::render;
use crate::support::{assert_has, assert_lacks, assert_matches, captures, merge};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

/// reddont serves src/public at the site root.
fn public_file(href: &str) -> PathBuf {
    PathBuf::from(format!("src/public{href}"))
}

/// "WIDTHxHEIGHT" from a PNG's IHDR chunk.
fn png_size(href: &str) -> String {
    let bytes = std::fs::read(public_file(href)).unwrap();
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "{href} is not a PNG");
    let number = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    format!("{}x{}", number(16), number(20))
}

#[test]
fn the_manifest_lists_png_icons_that_exist_at_their_stated_sizes() {
    let manifest: Value = serde_json::from_slice(&std::fs::read(public_file("/manifest.json")).unwrap()).unwrap();
    let mut listed = Vec::new();
    for icon in manifest["icons"].as_array().unwrap() {
        assert_eq!(icon["type"], "image/png");
        let src = icon["src"].as_str().unwrap();
        assert_eq!(png_size(&format!("/{}", src.trim_start_matches('/'))), icon["sizes"]);
        listed.push(format!("{} {}", icon["purpose"].as_str().unwrap_or("any"), icon["sizes"].as_str().unwrap()));
    }
    assert_eq!(listed, ["any 192x192", "any 512x512", "maskable 192x192", "maskable 512x512"]);
}

#[test]
fn pages_link_a_favicon_and_touch_icon_that_exist() {
    let html = render("login", json!({ "oidcEnabled": false, "redirect": "/" }));
    let hrefs = captures(&html, r#"<link rel="(?:icon|apple-touch-icon)"[^>]* href="([^"]+)""#);
    assert_eq!(hrefs, ["/favicon.ico", "/favicon.svg", "/apple-touch-icon.png"]);
    for href in hrefs {
        assert!(public_file(&href).exists(), "{href}");
    }
    assert_eq!(png_size("/apple-touch-icon.png"), "180x180");
}

fn user() -> Value {
    json!({ "username": "reader", "themePreference": "dark" })
}

fn feed_with(subscriptions: &[&str], changes: Value) -> String {
    let locals = json!({
        "subreddit": "NightSky", "posts": { "after": null, "posts": [] }, "about": null, "recentOnly": false,
        "query": { "sort": "hot", "view": "card" }, "user": user(), "isSubbed": true, "subscribedSubs": [],
        "currentUrl": "/r/NightSky", "navSubscriptions": subscriptions,
    });
    render("index", merge(locals, changes))
}

fn feed(subscriptions: &[&str]) -> String {
    feed_with(subscriptions, json!({}))
}

fn subscriptions_page(subscriptions: &[&str]) -> String {
    render("subs", json!({ "user": user(), "query": {}, "navSubscriptions": subscriptions }))
}

/// The phone drawer's panel, from the page's markup.
fn drawer(html: &str) -> &str {
    let panel = &html[html.find(r#"<nav class="m-drawer-panel""#).expect("the page has a drawer")..];
    &panel[..panel.find("</nav>").unwrap()]
}

#[test]
fn the_drawer_lists_each_subscription_under_the_feeds_with_a_link_to_edit_them() {
    let html = feed(&["CozyCorners", "NightSky", "TrailNotes"]);
    let panel = drawer(&html);
    for part in [
        r#"<a class="m-drawer-item" href="/?view=card">"#,
        r#"<a class="m-drawer-item" href="/r/popular?view=card">"#,
        r#"<a class="m-drawer-item" href="/r/all?view=card">"#,
        r#"<h2 class="m-drawer-heading" id="m-drawer-subs-title">Subscriptions</h2>"#,
        r#"<a class="m-drawer-edit" href="/subs?view=card" aria-label="Edit subscriptions">Edit</a>"#,
    ] {
        assert_has(panel, part);
    }
    let listed = captures(panel, r#"class="m-drawer-item m-drawer-sub" href="([^"]+)""#);
    assert_eq!(listed, ["/r/CozyCorners?view=card", "/r/NightSky?view=card", "/r/TrailNotes?view=card"]);
    assert_matches(
        panel,
        r##"<span class="m-sub-avatar m-only" aria-hidden="true" style="background-color:#[0-9a-f]{6}">T</span><span class="m-drawer-sub-name">r/TrailNotes</span>"##,
    );
}

#[test]
fn the_drawer_leaves_search_and_the_account_links_to_the_header() {
    let html = feed_with(&["NightSky"], json!({ "user": merge(user(), json!({ "enableSaving": 1 })) }));
    for route in ["/search", "/dashboard", "/saved", "/logout"] {
        assert_lacks(drawer(&html), &format!(r#"href="{route}"#));
    }
}

#[test]
fn the_drawer_marks_the_page_being_read() {
    let html = feed(&["CozyCorners", "NightSky"]);
    assert_has(drawer(&html), r#"href="/r/NightSky?view=card" data-sub="nightsky" aria-current="page""#);
    assert_eq!(drawer(&html).matches("aria-current").count(), 1);

    let home = feed_with(&["NightSky"], json!({ "isHomePage": true }));
    assert_has(drawer(&home), r#"<a class="m-drawer-item" href="/?view=card" aria-current="page">"#);
    assert_eq!(drawer(&home).matches("aria-current").count(), 1);
}

#[test]
fn the_drawer_gives_each_community_its_own_color_the_same_on_every_page() {
    let colors = |subscriptions: &[&str]| -> BTreeMap<String, String> {
        let html = feed(subscriptions);
        let avatar = r##"data-sub="([^"]+)"[^>]*><span class="m-sub-avatar m-only" aria-hidden="true" style="background-color:(#[0-9a-f]{6})""##;
        let found = regex::Regex::new(avatar).unwrap();
        found.captures_iter(drawer(&html)).map(|found| (found[1].to_string(), found[2].to_string())).collect()
    };
    let all = colors(&["CozyCorners", "NightSky", "SelfHosted", "SlowSunday", "SmallProjects", "TrailNotes"]);
    let some = colors(&["TrailNotes", "Other", "NightSky"]);
    assert_eq!([&some["nightsky"], &some["trailnotes"]], [&all["nightsky"], &all["trailnotes"]]);
    assert_eq!(colors(&["nightsky"])["nightsky"], all["nightsky"]);
    // Not one color for everything, as Reddit's fallback would give.
    assert!(all.values().collect::<HashSet<_>>().len() > 2);
}

#[test]
fn the_drawer_keeps_recent_and_the_filter_for_a_list_longer_than_a_screen() {
    let names: Vec<String> = (0..11).map(|number| format!("sub{number}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let short = feed(&names[..10]);
    assert_lacks(drawer(&short), "m-drawer-recent");
    assert_lacks(drawer(&short), "m-drawer-filter");

    let long = feed(&names);
    let long = drawer(&long);
    // Both wait, hidden, for the script that fills Recent and wires the filter.
    assert_has(
        long,
        r#"<section class="m-drawer-section m-drawer-recent" hidden aria-labelledby="m-drawer-recent-title">"#,
    );
    assert_matches(
        long,
        r#"<input class="m-drawer-filter" type="search" placeholder="Filter subscriptions"[^>]* hidden/?>"#,
    );
    assert!(long.find("m-drawer-recent") < long.find("m-drawer-subs"));
}

#[test]
fn the_drawer_points_to_community_search_when_there_are_no_subscriptions() {
    let html = feed(&[]);
    assert_has(drawer(&html), r#"<p class="m-drawer-empty">No subscriptions yet.</p>"#);
    assert_has(drawer(&html), r#"<a class="m-drawer-item" href="/sub-search?view=card">"#);
}

#[test]
fn subscriptions_have_a_joined_toggle_on_a_phone_and_keep_desktops_unsubscribe() {
    let html = subscriptions_page(&["NightSky", "TrailNotes"]);
    for part in [
        r#"<button class="add-bulk-btn" type="button" onclick="toggleBulkAdd()" aria-controls="bulk-add-container" aria-expanded="false">Bulk add</button>"#,
        r#"<button class="m-join m-join-sm is-joined" type="button" data-join-sub="NightSky" data-joined="1" onclick="toggleJoin(this)">Joined</button>"#,
        r#"<div class="d-only" id="button-container"><button onclick="toggleSub('TrailNotes')" id="thinger_TrailNotes">unsubscribe</button></div>"#,
    ] {
        assert_has(&html, part);
    }
}

#[test]
fn unsubscribe_all_comes_after_the_list_away_from_the_filter() {
    let html = subscriptions_page(&["NightSky"]);
    let at = |part: &str| html.find(part).unwrap_or_else(|| panic!("{part} is not on the page"));
    let remove_all = r#"<div class="subs-danger"><button class="danger-btn" type="button" onclick="confirmUnsubscribeAll()">Unsubscribe All</button></div>"#;
    assert!(at(r#"id="subs-filter""#) < at(r#"data-subreddit="NightSky""#));
    assert!(at(r#"data-subreddit="NightSky""#) < at(remove_all));
    assert_lacks(&subscriptions_page(&[]), r#"class="subs-danger""#);
}
