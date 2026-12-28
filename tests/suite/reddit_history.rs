//! The pages of what the reader's own Reddit account wrote.
use crate::reddit::{READER, asked, credential, site, write_as};
use crate::site::{Page, Site};
use crate::support::{assert_has, assert_lacks};
use serde_json::json;

async fn get(site: &Site, route: &str) -> Page {
    site.get(route).by(READER).await
}

#[tokio::test]
async fn writing_shows_the_accounts_karma_linking_its_posts_and_comments() {
    for headers in [json!({ "cookie": "reddit_session=mine" }), json!({ "authorization": "Bearer mine" })] {
        let site = site(&[]).await;
        write_as(&site, headers);
        let page = get(&site, "/r/test").await;
        let karma = concat!(
            r#"<a class="account-link" href="/dashboard?view=compact">reader</a><span class="userkarma d-only">("#,
            r#"<a href="/user/reader/submitted?view=compact" title="u/reader's post karma">30</a>·"#,
            r#"<a href="/user/reader/comments?view=compact" title="u/reader's comment karma">2,688</a>)</span>"#,
        );
        for part in [
            karma,
            r#"<a class="m-menu-item" href="/user/reader/submitted?view=compact">"#,
            r#"<span class="m-menu-count" title="comment karma">2,688</span>"#,
        ] {
            assert_has(page.html(), part);
        }
    }
}

#[tokio::test]
async fn read_only_shows_no_karma_or_pages_and_does_not_ask_who_is_writing() {
    let site = site(&[]).await;
    credential(&site, READER, json!({ "authorization": "Bearer mine" }));
    assert_lacks(get(&site, "/r/test").await.html(), "userkarma");
    assert_eq!(get(&site, "/user/reader/comments").await.status, 404);
    assert!(asked(&site).iter().all(|sent| sent.url.path() != "/api/v1/me"));
}

#[tokio::test]
async fn the_accounts_posts_list_newest_first_in_pages() {
    for headers in [json!({ "cookie": "reddit_session=mine" }), json!({ "authorization": "Bearer mine" })] {
        let site = site(&[]).await;
        write_as(&site, headers);
        let first = get(&site, "/user/reader/submitted").await;
        for part in [
            "<title>posts by reader · reddont </title>",
            r#"<li class="selected"><a href="/user/reader/submitted?view=compact">submitted</a></li>"#,
            r#"<a href="/user/reader/comments?view=compact">comments</a>"#,
            r#"href="/user/reader/submitted?view=compact&amp;after=t3_link1&amp;count=2""#,
        ] {
            assert_has(first.html(), part);
        }
        let at = |id: &str| first.html().find(&format!("/comments/{id}?")).unwrap();
        assert!(at("mine1") < at("link1"));

        let next = get(&site, "/user/reader/submitted?view=compact&after=t3_link1&count=2").await;
        assert_has(next.html(), "/comments/old1?");
        assert_lacks(next.html(), "/comments/mine1?");
        assert_lacks(next.html(), "view more:");
    }
}

#[tokio::test]
async fn the_accounts_comments_list_under_their_posts_with_edit_and_delete() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer mine" }));
    let page = get(&site, "/user/Reader/comments?view=card").await;
    for part in [
        "<title>comments by reader · reddont </title>",
        r#"<a class="saved-comment-title" href="/comments/post1?view=card">Authenticated feed</a>"#,
        r#"<a href="/r/test?view=card">r/test</a>"#,
        "Fixture comment",
        r#"href="/reddit/edit/post1/c1""#,
        r#"href="/reddit/delete/post1/c1""#,
        r#"<li class="selected"><a href="/user/reader/comments?view=card">comments</a></li>"#,
    ] {
        assert_has(page.html(), part);
    }
}

#[tokio::test]
async fn an_account_without_posts_or_comments_or_more_of_them_says_so() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer newcomer" }));
    for (route, message) in [
        ("/user/reader/submitted", "No posts yet."),
        ("/user/reader/comments", "No comments yet."),
        ("/user/reader/submitted?after=t3_link1&count=25", "Nothing more."),
    ] {
        let page = get(&site, route).await;
        assert_has(page.html(), &format!(r#"<p class="search-message">{message}</p>"#));
    }
}

#[tokio::test]
async fn another_accounts_pages_and_other_listings_are_not_found() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer mine" }));
    for route in ["/user/someone/comments", "/user/reader/gilded", "/user/reader/constructor"] {
        assert_eq!(get(&site, route).await.status, 404, "{route}");
    }
}

#[tokio::test]
async fn when_reddit_does_not_say_who_is_writing_there_is_no_karma_and_the_pages_say_so() {
    let site = site(&[]).await;
    write_as(&site, json!({ "authorization": "Bearer expired" }));
    assert_lacks(get(&site, "/r/test").await.html(), "userkarma");
    let page = get(&site, "/user/reader/comments").await;
    assert_eq!(page.status, 502);
    assert_has(page.text(), "Reddit couldn't load your comments.");
}
