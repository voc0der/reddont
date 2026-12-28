use reddont::utils::reddit_page::read_listing_page;

// Trimmed from old.reddit.com pages as served on 2026-11-03.
const LISTING_PAGE: &str = r#"<!doctype html><html><head><link rel="next" href="/head?after=t3_head"></head><body>
<div class="side"><div class=" thing id-t3_side link" data-fullname="t3_side" data-type="link"></div></div>
<div class="content" role="main"><div id="siteTable" class="sitetable linklisting">
<div class=" thing id-t3_ad promoted link" data-fullname="t3_ad" data-type="link" data-promoted="true" data-subreddit-fullname="t5_ads"></div>
<div class=" thing id-t3_first linkflair odd&#32; link self" id="thing_t3_first" onclick="click_thing(this)" data-fullname="t3_first" data-type="link" data-subreddit="linux" data-subreddit-fullname="t5_linux" data-promoted="false"><a class="title" href="/r/linux/comments/first/">First</a></div>
<div class="clearleft"></div>
<div class=" thing id-t3_second even&#32; link" id="thing_t3_second" data-fullname="t3_second" data-type="link" data-subreddit-fullname="t5_bsd" data-promoted="false"></div>
<div class=" thing id-t3_first odd&#32; link" data-fullname="t3_first" data-type="link" data-promoted="false"></div>
<script id="crosspost-thing-preview" type="text/template"><div class="crosspost-thing-preview thing" data-fullname="t3_template"></div></script>
<div class="nav-buttons"><span class="nextprev">view more:&#32;<span class="next-button"><a href="https://old.reddit.com/r/linux/new/?limit=5&amp;count=5&amp;after=t3_second" rel="nofollow next" >next &rsaquo;</a></span></span></div>
</div></div></body></html>"#;

const SEARCH_PAGE: &str = r#"<!doctype html><html><body><div class="content" role="main">
<div class=" listing search-result-listing">
<div class="search-result-group"><header class="search-result-group-header">subreddits</header>
<div class=" search-result search-result-subreddit" data-fullname="t5_linux"><div class="search-result-meta"></div></div></div>
<div class="search-result-group">
<div class=" search-result search-result-link has-thumbnail no-linkflair" data-fullname="t3_found"><div class="search-result-meta"></div><div class="search-result-body"></div></div>
<div class=" search-result search-result-link has-linkflair" data-fullname="t3_also"><div class="search-result-footer"></div></div>
</div>
<footer><div class="nav-buttons"><span class="nextprev">view more:&#32;<a href="https://old.reddit.com/search?q=linux&amp;type=link&amp;sort=new&amp;count=25&amp;after=t3_also" rel="nofollow next" >next &rsaquo;</a></span></div></footer>
</div></div></body></html>"#;

#[test]
fn lists_a_feeds_posts_in_order_without_ads_with_their_communities_and_next_page() {
    let page = read_listing_page(LISTING_PAGE).unwrap();
    assert_eq!(page.names, ["t3_first", "t3_second"]);
    assert_eq!(page.communities.len(), 2);
    assert_eq!([&page.communities["t3_first"], &page.communities["t3_second"]], ["t5_linux", "t5_bsd"]);
    assert_eq!(page.after.as_deref(), Some("t3_second"));
}

#[test]
fn lists_a_searchs_communities_and_posts_in_order_with_the_next_page() {
    let page = read_listing_page(SEARCH_PAGE).unwrap();
    assert_eq!(page.names, ["t5_linux", "t3_found", "t3_also"]);
    assert!(page.communities.is_empty());
    assert_eq!(page.after.as_deref(), Some("t3_also"));
}

#[test]
fn lists_a_users_comments_in_order_with_the_next_page_for_delete_all_and_edit_all() {
    let page = read_listing_page(r#"<div id="siteTable" class="sitetable linklisting">
        <div class=" thing id-t1_newer comment" data-fullname="t1_newer" data-type="comment" data-subreddit-fullname="t5_linux"></div>
        <div class=" thing id-t1_older comment" data-fullname="t1_older" data-type="comment"></div>
        <div class="nav-buttons"><span class="next-button"><a href="https://old.reddit.com/user/someone/comments/?count=25&amp;after=t1_older" rel="nofollow next">next &rsaquo;</a></span></div>
    </div>"#).unwrap();
    assert_eq!(page.names, ["t1_newer", "t1_older"]);
    assert_eq!(page.after.as_deref(), Some("t1_older"));
}

#[test]
fn reads_an_empty_listing_as_no_posts_and_no_next_page() {
    for html in [
        r#"<div id="siteTable" class="sitetable linklisting"><p id="noresults" class="error">there doesn't seem to be anything here</p></div>"#,
        r#"<p id="noresults" class="error">no results</p>"#,
    ] {
        let page = read_listing_page(html).unwrap();
        assert!(page.names.is_empty() && page.communities.is_empty() && page.after.is_none(), "{html}");
    }
}

#[test]
fn rejects_pages_without_a_listing_and_unusable_names_or_cursors() {
    let sign_in = r#"<form id="login-form"><div class="thing" data-fullname="t3_a"></div></form>"#;
    assert!(read_listing_page(sign_in).is_none());
    assert!(read_listing_page("").is_none());

    let odd = read_listing_page(
        r#"<div id="siteTable">
        <div class="thing" data-fullname="t2_account"></div>
        <div class="thing" data-fullname="t3_ok" data-subreddit-fullname="bogus"></div>
        <div class="thing" data-fullname="t3_bad name"></div>
        <a rel="next" href="/r/x/?after=javascript:alert(1)">next</a>
        <a rel="next" href="/r/x/?after=t3_later">next</a>
    </div>"#,
    )
    .unwrap();
    assert_eq!(odd.names, ["t3_ok"]);
    assert!(odd.communities.is_empty() && odd.after.is_none());
    let unusable = r#"<div id="siteTable"><a rel="next" href="http://[">next</a></div>"#;
    assert!(read_listing_page(unusable).unwrap().after.is_none());
}
