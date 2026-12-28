//! The service worker: what it keeps for offline, and what it leaves alone.
use crate::support::assert_matches;
use crate::tab::{Tab, js};
use serde_json::{Value, json};

/// The worker with an empty cache, in a browser prepared by this code.
fn worker_with(prepare: &str) -> Tab {
    let tab = Tab::open("");
    tab.run(include_str!("tab/worker.js"));
    tab.run(prepare);
    tab.load("public/service-worker.js");
    tab
}

fn worker() -> Tab {
    worker_with("")
}

fn ask_with(worker: &Tab, url: &str, request: Value) -> Result<Value, String> {
    worker.attempt(&format!("ask({}, {request})", js(url)))
}

/// The text the worker answers with, or None when it leaves the request to the
/// browser.
fn ask(worker: &Tab, url: &str) -> Option<String> {
    ask_with(worker, url, json!({})).unwrap()["text"].as_str().map(String::from)
}

fn install(worker: &Tab) {
    worker.eval("send('install')");
}

fn go_offline(worker: &Tab) {
    worker.eval("network.is_online = false");
}

fn cache_names(worker: &Tab) -> Vec<String> {
    serde_json::from_value(worker.eval("caches.keys()")).unwrap()
}

const FAILED: &str = "Failed to fetch";

#[test]
fn installing_caches_the_app_shell_and_starts_the_worker_at_once() {
    let worker = worker();
    install(&worker);
    let names = cache_names(&worker);
    assert_eq!(names.len(), 1);
    assert_matches(&names[0], "^reddont-v.+-static$");
    let kept = worker.eval("[...[...caches.stores.values()][0].entries.keys()].map((url) => new URL(url).pathname)");
    // Not "/": each install would load a whole feed from Reddit again.
    let shell = [
        "/styles.css",
        "/mobile.css",
        "/desktop.css",
        "/offline",
        "/favicon.svg",
        "/icons/icon-192.png",
        "/icons/icon-512.png",
    ];
    assert_eq!(kept, json!(shell));
    assert_eq!(worker.eval("calls.skipWaiting"), 1);
}

#[test]
fn activating_removes_only_the_caches_of_earlier_releases() {
    let worker = worker();
    install(&worker);
    ask(&worker, "/r/test");
    let mut kept = cache_names(&worker);
    assert_eq!(kept.len(), 2);
    kept.push("another-app".into());
    for name in ["reddont-v0.0.1-static", "reddont-v0.0.1-dynamic", "another-app"] {
        worker.eval(&format!("caches.open({}).then(() => null)", js(name)));
    }
    worker.eval("send('activate')");
    assert_eq!(cache_names(&worker), kept);
    assert_eq!(worker.eval("[calls.claim, calls.preload]"), json!([1, 1]));

    // Some browsers can't request a page while the worker starts.
    let older = worker_with("self.registration = {};");
    older.eval("send('activate')");
    assert_eq!(older.eval("[calls.claim, calls.preload]"), json!([1, 0]));
}

#[test]
fn writes_other_sites_media_and_extensions_are_left_to_the_browser() {
    let worker = worker();
    for (url, request) in [
        ("/subscribe", json!({ "method": "POST" })),
        ("https://i.redd.it/photo.jpg", json!({})),
        ("/proxy/i.redd.it/photo.jpg", json!({})),
        ("/media/clip.mp4", json!({ "destination": "video" })),
        ("/vendor/dash.all.min.js", json!({ "headers": { "Range": "bytes=0-" } })),
        ("chrome-extension://abc/script.js", json!({})),
    ] {
        assert_eq!(ask_with(&worker, url, request).unwrap(), Value::Null, "{url}");
    }
    assert_eq!(worker.eval("network.asked"), json!([]));
}

#[test]
fn styles_and_scripts_use_the_network_first_and_then_a_kept_copy() {
    let worker = worker_with("network.missing.push('/comments.js');");
    assert_eq!(ask(&worker, "/styles.css").unwrap(), "network /styles.css");
    assert_eq!(ask_with(&worker, "/comments.js", json!({})).unwrap()["status"], 404);
    go_offline(&worker);
    assert_eq!(ask(&worker, "/styles.css").unwrap(), "network /styles.css");
    assert_eq!(ask_with(&worker, "/comments.js", json!({})).unwrap_err(), FAILED);
}

#[test]
fn a_pages_versioned_styles_fall_back_to_the_copy_from_installing() {
    let worker = worker();
    install(&worker);
    ask(&worker, "/mobile.css?v=1");
    go_offline(&worker);
    assert_eq!(ask(&worker, "/styles.css?v=1").unwrap(), "cached /styles.css");
    // The exact version wins over the installed copy.
    assert_eq!(ask(&worker, "/mobile.css?v=1").unwrap(), "network /mobile.css");
}

#[test]
fn a_page_requested_while_the_worker_started_is_not_requested_again() {
    let worker = worker();
    let page = ask_with(&worker, "/r/test", json!({ "preload": "preloaded" })).unwrap();
    assert_eq!(page["text"], "preloaded");
    assert_eq!(worker.eval("network.asked"), json!([]));
    go_offline(&worker);
    assert_eq!(ask(&worker, "/r/test").unwrap(), "preloaded");
}

#[test]
fn images_and_icons_come_from_the_cache_once_kept() {
    let worker = worker();
    ask(&worker, "/icons/icon-192.png");
    go_offline(&worker);
    assert_eq!(ask(&worker, "/icons/icon-192.png").unwrap(), "network /icons/icon-192.png");
    assert_eq!(worker.eval("network.asked.length"), 1);
    assert_eq!(ask_with(&worker, "/assets/nsfw.svg", json!({})).unwrap_err(), FAILED);
}

#[test]
fn api_and_subscription_requests_always_use_the_network() {
    let worker = worker();
    for url in ["/api/r/test/posts", "/unsubscribe-all"] {
        assert_eq!(ask(&worker, url).unwrap(), format!("network {url}"));
    }
    go_offline(&worker);
    assert_eq!(ask_with(&worker, "/api/r/test/posts", json!({})).unwrap_err(), FAILED);
    assert!(cache_names(&worker).is_empty());
}

#[test]
fn pages_fall_back_to_a_kept_copy_and_then_to_the_offline_page() {
    let worker = worker();
    install(&worker);
    ask(&worker, "/r/test");
    go_offline(&worker);
    assert_eq!(ask(&worker, "/r/test").unwrap(), "network /r/test");
    assert_eq!(ask(&worker, "/r/other").unwrap(), "cached /offline");
}

#[test]
fn pages_with_nothing_kept_get_a_short_offline_page() {
    let worker = worker();
    go_offline(&worker);
    let page = ask_with(&worker, "/r/test", json!({})).unwrap();
    assert_eq!((&page["status"], &page["type"]), (&json!(503), &json!("text/html")));
    assert!(page["text"].as_str().unwrap().contains("You are currently offline"));
}

#[test]
fn an_update_takes_over_early_only_when_a_page_of_this_site_asks() {
    let worker = worker_with(
        "pages.page = { url: `${ORIGIN}/r/test` };
        pages.embedded = { url: 'https://elsewhere.example/' };",
    );
    let send = |message: Value| {
        worker.eval(&format!("send('message', {message})"));
        worker.eval("calls.skipWaiting")
    };
    let skip = json!({ "type": "SKIP_WAITING" });
    for refused in [
        json!({ "data": null, "source": { "id": "page" } }),
        json!({ "data": { "type": "CLAIM" }, "source": { "id": "page" } }),
        json!({ "data": skip, "origin": "https://elsewhere.example", "source": { "id": "page" } }),
        json!({ "data": skip, "source": null }),
        json!({ "data": skip, "source": { "id": "closed" } }),
        json!({ "data": skip, "source": { "id": "embedded" } }),
    ] {
        assert_eq!(send(refused.clone()), 0, "{refused}");
    }
    assert_eq!(send(json!({ "data": skip, "origin": "https://reddont.test", "source": { "id": "page" } })), 1);
}
