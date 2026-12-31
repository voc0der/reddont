use reddont::utils::reddit_links::{local_reddit_path, localize_reddit_links, pasted_reddit_path};

#[test]
fn maps_posts_and_comments_on_any_reddit_host_to_reddonts_routes() {
    for (href, path) in [
        ("https://www.reddit.com/r/LocalLLaMA/comments/1tjmvx6/heretic/", "/comments/1tjmvx6"),
        ("https://old.reddit.com/r/test/comments/abc123/", "/comments/abc123"),
        ("https://reddit.com/r/test/comments/abc123?utm_source=share", "/comments/abc123"),
        ("https://np.reddit.com/r/test/comments/abc123/title/def456/?context=3", "/comments/abc123/comment/def456"),
        ("https://www.reddit.com/r/test/comments/abc123/comment/def456/", "/comments/abc123/comment/def456"),
        ("https://www.reddit.com/comments/abc123", "/comments/abc123"),
        ("https://www.reddit.com/user/someone/comments/abc123/title/", "/comments/abc123"),
        ("https://redd.it/abc123", "/comments/abc123"),
        ("/r/test/comments/abc123/title/def456/", "/comments/abc123/comment/def456"),
    ] {
        assert_eq!(local_reddit_path(href).as_deref(), Some(path), "{href}");
    }
}

#[test]
fn maps_share_links_and_communities() {
    for (href, path) in [
        ("https://www.reddit.com/r/LocalLLaMA/s/ktsZE4emLw", "/r/LocalLLaMA/s/ktsZE4emLw"),
        ("https://www.reddit.com/r/LocalLLaMA/", "/r/LocalLLaMA"),
        ("https://old.reddit.com/r/pics+aww", "/r/pics+aww"),
        ("/r/test", "/r/test"),
    ] {
        assert_eq!(local_reddit_path(href).as_deref(), Some(path), "{href}");
    }
}

#[test]
fn leaves_other_links_alone() {
    for href in [
        "https://example.com/r/test/comments/abc123/",
        "https://notreddit.com/r/test/comments/abc123/",
        "https://www.reddit.com.example.com/r/test/comments/abc123/",
        "//example.com/r/test/comments/abc123/",
        "https://i.redd.it/photo.jpg",
        "https://www.reddit.com/user/someone",
        "https://www.reddit.com/r/test/wiki/index",
        "https://www.reddit.com/r/test/top/",
        "/u/someone",
        "#anchor",
        "javascript:alert(1)",
        "mailto:someone@example.com",
        // Not a URL at all.
        "https://[reddit.com/r/test",
    ] {
        assert_eq!(local_reddit_path(href), None, "{href}");
    }
}

#[test]
fn maps_a_pasted_link_with_or_without_its_scheme() {
    for (text, path) in [
        ("https://www.reddit.com/r/test/comments/abc123/title/?tl=de", "/comments/abc123"),
        (" http://old.reddit.com/r/test/comments/abc123/title/def456/\n", "/comments/abc123/comment/def456"),
        ("www.reddit.com/r/test/comments/abc123/title/", "/comments/abc123"),
        ("reddit.com/r/test", "/r/test"),
        ("redd.it/abc123", "/comments/abc123"),
        ("https://www.reddit.com/r/test/s/ktsZE4emLw", "/r/test/s/ktsZE4emLw"),
    ] {
        assert_eq!(pasted_reddit_path(text).as_deref(), Some(path), "{text}");
    }
}

#[test]
fn leaves_other_text_to_search_for() {
    for text in [
        "",
        "gpu",
        "best gpu for r/test",
        "r/test",
        "/r/test",
        "/r/test/comments/abc123/title/",
        "site:reddit.com/r/test",
        "reddit.com",
        "why does https://www.reddit.com/r/test/comments/abc123/title/ say so",
        "https://www.reddit.com/user/someone",
        "https://example.com/r/test/comments/abc123/",
        "ftp://www.reddit.com/r/test",
    ] {
        assert_eq!(pasted_reddit_path(text), None, "{text}");
    }
}

#[test]
fn rewrites_only_the_href_of_links_to_reddit() {
    let html = concat!(
        r#"<div class="md"><p>See <a href="https://www.reddit.com/r/test/comments/abc123/title/?a=1&amp;b=2">this thread</a>, "#,
        r#"<a rel="nofollow" href="https://www.reddit.com/r/LocalLLaMA/s/ktsZE4emLw">https://www.reddit.com/r/LocalLLaMA/s/ktsZE4emLw</a> "#,
        r#"and <a href="https://example.com/">elsewhere</a>.</p></div>"#,
    );
    let localized = concat!(
        r#"<div class="md"><p>See <a href="/comments/abc123">this thread</a>, "#,
        r#"<a rel="nofollow" href="/r/LocalLLaMA/s/ktsZE4emLw">https://www.reddit.com/r/LocalLLaMA/s/ktsZE4emLw</a> "#,
        r#"and <a href="https://example.com/">elsewhere</a>.</p></div>"#,
    );
    assert_eq!(localize_reddit_links(html), localized);
}

#[test]
fn passes_through_html_without_links() {
    assert_eq!(localize_reddit_links("<p>reddit.com/r/test</p>"), "<p>reddit.com/r/test</p>");
}
