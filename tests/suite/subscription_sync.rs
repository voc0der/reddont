//! "Sync from Reddit" on the subscriptions page: how the reader's list differs
//! from their Reddit account's, and the changes they choose.
use crate::reddit::credential;
use crate::site::Site;
use crate::support::{assert_has, assert_lacks};
use crate::tab::Tab;
use crate::web::{Reply, Sent};
use serde_json::{Value, json};

const READER: i64 = 1;
const SHARER: i64 = 2;

fn page(names: &[&str], after: Option<&str>) -> Reply {
    let subscribed = names.iter().map(|name| json!({ "display_name": name, "user_is_subscriber": true }));
    // Not a subscription, whatever it's doing in the list.
    let other = json!({ "display_name": "Unrelated", "user_is_subscriber": null });
    let children: Vec<Value> = subscribed.chain([other]).map(|data| json!({ "kind": "t5", "data": data })).collect();
    Reply::json(json!({ "kind": "Listing", "data": { "after": after, "children": children } }))
}

/// What Reddit lists depends on the credential, as its value says.
fn reddit(sent: &Sent) -> Reply {
    let path = match sent.host() {
        "old.reddit.com" => "/subreddits/mine/subscriber.json",
        "oauth.reddit.com" => "/subreddits/mine/subscriber",
        host => panic!("nothing should ask {host}"),
    };
    assert_eq!((sent.url.path(), sent.param("limit").as_str()), (path, "100"));
    let who = sent.header("cookie").or(sent.header("authorization")).unwrap();
    match (who.trim_start_matches("reddit_session=").trim_start_matches("Bearer "), sent.param("after").as_str()) {
        ("mine", "") => page(&["TrailNotes", "nightsky"], Some("t5_next")),
        ("mine", "t5_next") => page(&["Bread", "TrailNotes"], None),
        ("broken", "") => page(&["TrailNotes"], Some("t5_next")),
        ("endless", _) => page(&["TrailNotes"], Some("t5_next")),
        ("nobody", _) => page(&[], None),
        _ => Reply::new(403, "<html>Blocked</html>"),
    }
}

/// A reader of r/NightSky and r/Zines, in read-only mode as accounts start.
async fn site(headers: Value) -> Site {
    let site = Site::start(&[], reddit).await;
    site.add_user("reader", false);
    credential(&site, READER, headers);
    for name in ["Zines", "NightSky"] {
        site.run("INSERT INTO subscriptions (user_id, subreddit) VALUES (?, ?)", (READER, name));
    }
    site
}

fn subscriptions(site: &Site) -> Vec<String> {
    site.texts("SELECT subreddit FROM subscriptions ORDER BY subreddit")
}

#[tokio::test]
async fn comparing_reads_every_page_and_changes_nothing() {
    for headers in [json!({ "cookie": "reddit_session=mine" }), json!({ "authorization": "Bearer mine" })] {
        let site = site(headers).await;
        assert_has(site.get("/subs").by(READER).await.html(), ">Sync from Reddit</button>");
        let page = site.get("/subscribe-sync").by(READER).await;
        assert_eq!(page.json(), json!({ "count": 2, "missing": ["Bread", "TrailNotes"], "extra": ["Zines"] }));
        assert_eq!(page.headers["cache-control"], "no-store");
        assert_eq!(subscriptions(&site), ["NightSky", "Zines"]);
    }
}

#[tokio::test]
async fn a_list_reddit_did_not_send_whole_is_not_compared() {
    for (who, status, message, requests) in [
        ("refused", 502, "Reddit didn't send your subscriptions.", 1),
        ("broken", 502, "Reddit didn't send your subscriptions.", 2),
        ("endless", 502, "Reddit didn't send your subscriptions.", 40),
        ("nobody", 404, "Your Reddit account has no subscriptions to sync.", 1),
    ] {
        let site = site(json!({ "cookie": format!("reddit_session={who}") })).await;
        let page = site.get("/subscribe-sync").by(READER).await;
        assert_eq!(page.status, status, "{who}");
        assert_has(page.text(), message);
        assert_eq!(site.web.sent().len(), requests, "{who}");
    }
}

#[tokio::test]
async fn only_the_readers_own_credential_can_sync() {
    let site = site(Value::Null).await;
    assert_eq!(site.add_user("sharer", false), SHARER);
    credential(&site, SHARER, json!({ "cookie": "reddit_session=mine" }));
    site.run("UPDATE users SET shareRedditCookie = 1 WHERE id = ?", [SHARER]);
    site.run("UPDATE users SET redditOAuthAppId = 'an-app-of-the-reader' WHERE id = ?", [READER]);
    let page = site.get("/subs").by(READER).await;
    assert_lacks(page.html(), ">Sync from Reddit</button>");
    assert_lacks(page.html(), r#"id="sync-container""#);
    let page = site.get("/subscribe-sync").by(READER).await;
    assert_eq!(page.status, 403);
    assert_has(page.text(), "Save your own Reddit session cookie or bearer token");
    assert!(site.web.sent().is_empty());
}

#[tokio::test]
async fn syncing_makes_the_chosen_changes_together_or_none() {
    let site = site(json!({ "cookie": "reddit_session=mine" })).await;
    let sync = |body: Value| site.post_json("/subscribe-sync", body).by(READER);
    let changes = json!({ "add": ["Bread", "nightsky", "not a name", 7], "remove": ["Zines", "Gone"] });

    let failing = site.failing("INSERT", "subscriptions");
    let page = sync(changes.clone()).await;
    assert_eq!((page.status, page.text()), (500, "Failed to sync subscriptions. Nothing was changed."));
    drop(failing);
    assert_eq!(subscriptions(&site), ["NightSky", "Zines"]);

    assert_eq!(sync(changes).await.json(), json!({ "added": 1, "removed": 1 }));
    assert_eq!(subscriptions(&site), ["Bread", "NightSky"]);
    assert_eq!(sync(json!({ "add": ["Zines"], "remove": [] })).await.json(), json!({ "added": 1, "removed": 0 }));
    assert_eq!(subscriptions(&site), ["Bread", "NightSky", "Zines"]);
    // Everything it needed from Reddit was in the comparison.
    assert!(site.web.sent().is_empty());
}

/// The section as src/views/feed.rs renders it, opened, with this for an answer.
fn open_sync(reply: Reply) -> Tab {
    let tab = Tab::open(
        r#"<button id="sync-btn" aria-expanded="false"></button><div id="sync-container" hidden>
        <p id="sync-message"></p><div id="sync-choices" hidden><p id="sync-missing"></p><p id="sync-extra"></p>
        <button id="sync-add"></button><button id="sync-replace"></button></div></div>"#,
    );
    tab.run("globalThis.setTimeout = (work) => work();");
    tab.load("views/scripts/subscriptions.js");
    tab.run("toggleSync()");
    assert_eq!(
        (tab.text("#sync-message").as_str(), tab.get("#sync-btn", "disabled")),
        ("Comparing with Reddit…", json!(true))
    );
    tab.answer(reply);
    tab
}

fn difference(count: usize, missing: &[&str], extra: &[&str]) -> Reply {
    Reply::json(json!({ "count": count, "missing": missing, "extra": extra }))
}

/// The text of each choice's part the reader sees.
fn shown(tab: &Tab) -> Vec<String> {
    let parts = ["#sync-missing", "#sync-extra", "#sync-add", "#sync-replace"];
    parts.iter().filter(|part| tab.get(part, "hidden") == false).map(|part| tab.text(part)).collect()
}

/// The changes the page's last request asks for.
fn changes(tab: &Tab) -> Value {
    let sent = tab.requests().pop().unwrap();
    assert_eq!((sent.method.as_str(), sent.url.as_str()), ("POST", "/subscribe-sync"));
    serde_json::from_str(&sent.body.unwrap()).unwrap()
}

#[test]
fn lists_that_differ_both_ways_offer_to_add_or_to_match() {
    for (code, remove, message) in
        [("applySync(false)", json!([]), "Added 2."), ("applySync(true)", json!(["Zines"]), "Added 2, removed 1.")]
    {
        let tab = open_sync(difference(2, &["Bread", "TrailNotes"], &["Zines"]));
        assert_eq!(tab.get("#sync-choices", "hidden"), false);
        assert_eq!(
            shown(&tab),
            [
                "Only on Reddit (2): r/Bread, r/TrailNotes",
                "Only here (1): r/Zines",
                "Add 2 from Reddit, keep the rest",
                "Match Reddit: add 2, remove 1",
            ]
        );
        assert_eq!(tab.requests().len(), 1);
        tab.run(code);
        assert_eq!(tab.get("#sync-choices", "hidden"), true);
        assert_eq!(changes(&tab), json!({ "add": ["Bread", "TrailNotes"], "remove": remove }));
        tab.answer(Reply::json(json!({ "added": 2, "removed": remove.as_array().unwrap().len() })));
        assert_eq!(tab.text("#sync-message"), message);
        assert_eq!(tab.recorded("reloads"), 1);
    }
}

#[test]
fn a_choice_that_would_change_nothing_is_not_offered() {
    let more = open_sync(difference(2, &["Bread"], &[]));
    assert_eq!(shown(&more), ["Only on Reddit (1): r/Bread", "Add 1 from Reddit"]);
    let fewer = open_sync(difference(2, &[], &["Zines"]));
    assert_eq!(shown(&fewer), ["Only here (1): r/Zines", "Match Reddit: remove 1"]);
    let same = open_sync(difference(2, &[], &[]));
    assert_eq!(same.text("#sync-message"), "Your subscriptions already match Reddit.");
    assert_eq!(same.get("#sync-choices", "hidden"), true);
}

#[test]
fn without_subscriptions_reddits_are_added_without_asking() {
    let tab = open_sync(difference(0, &["Bread"], &[]));
    assert_eq!(changes(&tab), json!({ "add": ["Bread"], "remove": [] }));
    tab.answer(Reply::json(json!({ "added": 1, "removed": 0 })));
    assert_eq!(tab.text("#sync-message"), "Added 1.");
    assert_eq!(tab.recorded("reloads"), 1);
}

#[test]
fn a_sync_that_fails_says_why_and_can_be_tried_again() {
    let refused = open_sync(Reply::new(502, "Reddit didn't send your subscriptions."));
    assert_eq!(refused.text("#sync-message"), "Reddit didn't send your subscriptions.");
    assert_eq!(refused.get("#sync-btn", "disabled"), false);
    // Closing and opening the section compares again.
    refused.run("toggleSync()");
    assert_eq!(refused.attribute("#sync-btn", "aria-expanded").as_deref(), Some("false"));
    refused.run("toggleSync()");
    assert_eq!(refused.requests().len(), 2);

    // The session ended, so the answer is the sign-in page.
    let signed_out = open_sync(Reply::redirect(302, "/login"));
    assert_eq!(signed_out.text("#sync-message"), "Could not sync. Reload the page and try again.");

    let unsaved = open_sync(difference(2, &["Bread"], &["Zines"]));
    unsaved.run("applySync(true)");
    unsaved.answer(Reply::new(500, "Failed to sync subscriptions. Nothing was changed."));
    assert_eq!(unsaved.text("#sync-message"), "Failed to sync subscriptions. Nothing was changed.");
    assert_eq!(unsaved.recorded("reloads"), 0);
}
