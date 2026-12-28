//! Delete all and Edit all, which go through everything an account wrote.
use crate::reddit::{READER, form, site, write_as, writes};
use crate::site::{Page, Site};
use crate::support::{assert_has, assert_lacks, capture};
use serde_json::{Value, json};
use std::time::Duration;

async fn dashboard(site: &Site) -> String {
    site.get("/dashboard").by(READER).await.html().to_string()
}

async fn cleanup(site: &Site, fields: &[(&str, &str)]) -> Page {
    site.post("/reddit/cleanup", fields).by(READER).await
}

const DELETE_ALL: [(&str, &str); 2] = [("action", "delete"), ("confirmed", "1")];

/// The job runs in the background; the dashboard reads its status here.
async fn finished(site: &Site) -> Value {
    for _ in 0..500 {
        let status = site.get("/reddit/cleanup/status").by(READER).await.json();
        if status["state"] != "running" {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the job never finished");
}

#[track_caller]
fn assert_status(status: &Value, state: &str, [found, done, skipped, failed]: [u32; 4]) {
    assert_eq!(status["state"], state, "{status}");
    let counts = ["found", "done", "skipped", "failed"].map(|name| status[name].clone());
    assert_eq!(counts, [json!(found), json!(done), json!(skipped), json!(failed)], "{status}");
}

#[track_caller]
fn assert_summary(status: &Value, start: &str) {
    let summary = status["summary"].as_str().unwrap();
    assert!(summary.starts_with(start), "{summary}");
}

/// What the writes sent since the last look were for, by this field.
fn written(site: &Site, field: &str) -> Vec<String> {
    let names = writes(site).iter().map(|sent| form(sent).remove(field).unwrap()).collect();
    site.web.forget();
    names
}

#[tokio::test]
async fn the_dashboard_offers_both_after_the_preferences_ready_only_while_writing() {
    let site = site(&[]).await;
    let read_only = dashboard(&site).await;
    let at = |part: &str| read_only.find(part).unwrap_or_else(|| panic!("no {part}"));
    let zone = at(r#"<fieldset class="dashboard-fieldset danger-zone" id="reddit-cleanup">"#);
    assert!(at("Save Preferences</button>") < zone && zone < at("<h2>api key</h2>"));
    let button = |action: &str, state: &str, label: &str| {
        format!(
            r#"<button class="danger-btn" type="submit" name="action" value="{action}"{state}>{label} all reddit posts</button>"#
        )
    };
    for part in [
        "<legend>delete or edit all reddit posts - burner account only</legend>",
        &button("delete", " disabled", "Delete"),
        &button("edit", " disabled", "Edit"),
        "Uncheck Read-only and save your own session cookie or bearer token to use these.",
    ] {
        assert_has(&read_only, part);
    }
    // Read-only can't start one either.
    assert_eq!(cleanup(&site, &DELETE_ALL).await.status, 403);
    assert!(site.web.sent().is_empty());

    write_as(&site, json!({ "authorization": "Bearer mine" }));
    let writing = dashboard(&site).await;
    for part in [
        &button("delete", "", "Delete"),
        &button("edit", "", "Edit"),
        // The prompt names the account the credential signs in to.
        r#"<form id="cleanup-form" action="/reddit/cleanup" method="POST" data-account="reader">"#,
        r#"<input type="hidden" name="confirmed" value="">"#,
        "window.confirm(question)",
    ] {
        assert_has(&writing, part);
    }
    assert_lacks(&writing, "Uncheck Read-only");
}

#[tokio::test]
async fn without_the_prompts_confirmation_a_page_asks_first_and_nothing_reaches_reddit() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer mine" }));
    let deleting = cleanup(&site, &[("action", "delete"), ("includeComments", "1")]).await;
    for part in [
        "<h1>Delete all reddit posts</h1>",
        "Delete every post and comment of u/reader on Reddit? This cannot be undone.",
        r#"<input type="hidden" name="confirmed" value="1">"#,
        r#"<input type="hidden" name="includeComments" value="1">"#,
        r#"<button class="danger-btn" type="submit">Delete all reddit posts</button>"#,
    ] {
        assert_has(deleting.html(), part);
    }

    let editing = cleanup(&site, &[("action", "edit"), ("text", "Line one\n<gone>")]).await;
    assert_has(editing.html(), "Replace the text of every text post of u/reader with the text below?");
    assert_has(editing.html(), "<pre class=\"cleanup-text\">Line one\n&lt;gone&gt;</pre>");
    assert_lacks(editing.html(), r#"name="includeComments""#);

    // Edit all needs its text; neither starts without a known action.
    for text in ["", "   ", &"x".repeat(10001)] {
        let page = cleanup(&site, &[("action", "edit"), ("text", text), ("confirmed", "1")]).await;
        assert_eq!((page.status, page.goes_to()), (303, "/dashboard?message=cleanup-text-invalid#reddit-cleanup"));
    }
    assert_eq!(cleanup(&site, &[("action", "wipe"), ("confirmed", "1")]).await.status, 400);
    assert!(writes(&site).is_empty());
}

#[tokio::test]
async fn delete_all_deletes_every_post_older_pages_included_and_comments_only_when_asked() {
    for (headers, host, listing) in [
        (json!({ "authorization": "Bearer mine" }), "oauth.reddit.com", "/user/reader/submitted"),
        (json!({ "cookie": "reddit_session=mine" }), "old.reddit.com", "/user/reader/submitted/"),
    ] {
        let site = site(&[]).await;
        write_as(&site, headers.clone());
        let started = cleanup(&site, &DELETE_ALL).await;
        assert_eq!((started.status, started.goes_to()), (303, "/dashboard?message=cleanup-started#reddit-cleanup"));
        let status = finished(&site).await;
        assert_status(&status, "done", [3, 3, 0, 0]);
        assert_eq!((&status["action"], &status["account"]), (&json!("delete"), &json!("reader")));
        assert_summary(&status, "Finished with the posts of u/reader: 3 deleted, 0 skipped, 0 failed.");
        assert!(writes(&site).iter().all(|sent| (sent.host(), sent.url.path()) == (host, "/api/del")));
        // Both pages of posts were read, and a second pass found nothing new.
        let mut listings = site.web.sent();
        listings.retain(|sent| sent.url.path().starts_with("/user/reader/"));
        assert_eq!(listings.iter().map(|sent| sent.url.path()).collect::<Vec<_>>(), [listing; 4]);
        for sent in listings {
            assert!(!sent.follows_redirects);
            assert_eq!(sent.header("cookie"), headers["cookie"].as_str());
        }
        assert_eq!(written(&site, "id"), ["t3_mine1", "t3_link1", "t3_old1"]);

        cleanup(&site, &[DELETE_ALL[0], DELETE_ALL[1], ("includeComments", "1")]).await;
        assert_status(&finished(&site).await, "done", [4, 4, 0, 0]);
        assert_eq!(written(&site, "id"), ["t3_mine1", "t3_link1", "t3_old1", "t1_c1"]);
        let summary = "Finished with the posts and comments of u/reader: 4 deleted, 0 skipped, 0 failed.";
        let shown = format!(r#"<p class="dashboard-help" id="cleanup-status" role="status">{summary}</p>"#);
        assert_has(&dashboard(&site).await, &shown);
    }
}

#[tokio::test]
async fn edit_all_replaces_text_leaving_link_posts_archived_posts_and_ones_already_done() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer mine" }));
    let fields = [("action", "edit"), ("text", "Overwritten & gone"), ("includeComments", "1"), ("confirmed", "1")];
    cleanup(&site, &fields).await;
    let status = finished(&site).await;
    assert_status(&status, "done", [4, 2, 2, 0]);
    // The status never carries the replacement text.
    assert_lacks(&status.to_string(), "Overwritten");
    for sent in writes(&site) {
        assert_eq!((sent.url.path(), form(&sent)["text"].as_str()), ("/api/editusertext", "Overwritten & gone"));
    }
    assert_eq!(written(&site, "thing_id"), ["t3_mine1", "t1_c1"]);

    // Run again, everything already says it.
    cleanup(&site, &fields).await;
    assert_status(&finished(&site).await, "done", [4, 0, 4, 0]);
    assert!(writes(&site).is_empty());
}

#[tokio::test]
async fn a_rate_limit_is_waited_out() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer throttled" }));
    cleanup(&site, &DELETE_ALL).await;
    assert_status(&finished(&site).await, "done", [3, 3, 0, 0]);
    // The first delete was refused once and sent again.
    assert_eq!(written(&site, "id"), ["t3_mine1", "t3_mine1", "t3_link1", "t3_old1"]);
}

#[tokio::test]
async fn stop_ends_the_only_job_before_its_next_write() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer throttled-always" }));
    cleanup(&site, &DELETE_ALL).await;
    // One job at a time.
    let again = cleanup(&site, &DELETE_ALL).await;
    assert_eq!(again.goes_to(), "/dashboard?message=cleanup-running#reddit-cleanup");
    for part in [
        r#"id="cleanup-status" role="status" data-running="1""#,
        r#"<form id="cleanup-stop" action="/reddit/cleanup/stop" method="POST">"#,
        r#"value="delete" disabled>Delete all reddit posts"#,
    ] {
        assert_has(&dashboard(&site).await, part);
    }
    let stop = site.post("/reddit/cleanup/stop", &[]).by(READER).await;
    assert_eq!(stop.goes_to(), "/dashboard?message=cleanup-stopping#reddit-cleanup");
    let stopped = finished(&site).await;
    assert_eq!((&stopped["state"], &stopped["done"]), (&json!("stopped"), &json!(0)));
    assert_summary(&stopped, "Stopped. Deleting the posts of u/reader");
    assert!(writes(&site).len() <= 2);
}

#[tokio::test]
async fn checking_read_only_stops_a_job_at_its_next_thing() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer throttled-always" }));
    cleanup(&site, &DELETE_ALL).await;
    assert_eq!(site.post("/update-preferences", &[("readOnly", "1")]).by(READER).await.status, 302);
    let mut page = dashboard(&site).await;
    while page.contains("data-running") {
        tokio::time::sleep(Duration::from_millis(10)).await;
        page = dashboard(&site).await;
    }
    let shown = capture(&page, r#"id="cleanup-status"[^>]*>([^<]*)"#);
    assert_has(&shown, "Stopped: Read-only was checked, or your Reddit credential changed.");
}

#[tokio::test]
async fn refused_writes_are_counted_with_the_last_reason() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer unavailable" }));
    cleanup(&site, &DELETE_ALL).await;
    let status = finished(&site).await;
    assert_status(&status, "done", [3, 0, 0, 3]);
    let reason = "Last failure: Reddit did not confirm the action. Check Reddit before trying again.";
    assert_has(status["summary"].as_str().unwrap(), reason);
    assert_eq!(writes(&site).len(), 3);
}

#[tokio::test]
async fn without_an_account_to_list_nothing_is_tried() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer expired" }));
    cleanup(&site, &DELETE_ALL).await;
    assert_summary(&finished(&site).await, "Reddit did not say which account your credential signs in to.");
    assert!(writes(&site).is_empty());
}

#[tokio::test]
async fn five_refusals_in_a_row_end_a_job_rather_than_one_for_every_post() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer suspended" }));
    cleanup(&site, &DELETE_ALL).await;
    let status = finished(&site).await;
    assert_status(&status, "failed", [5, 0, 0, 5]);
    assert_summary(&status, "Stopped after 5 failures in a row.");
    assert_eq!(written(&site, "id"), [1, 2, 3, 4, 5].map(|n| format!("t3_many{n}")));
}

#[tokio::test]
async fn a_job_that_breaks_says_so_and_another_can_start() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer throttled-always" }));
    cleanup(&site, &DELETE_ALL).await;
    // It can't check Read-only before its next write, so it doesn't write.
    let locked = site.locked();
    site.wait_for_log("database is locked").await;
    drop(locked);
    let status = finished(&site).await;
    assert_eq!(status["state"], "failed");
    assert_summary(&status, "Something went wrong. Check Reddit, then run it again.");

    write_as(&site, json!({ "authorization": "Bearer mine" }));
    cleanup(&site, &DELETE_ALL).await;
    assert_status(&finished(&site).await, "done", [3, 3, 0, 0]);
}
