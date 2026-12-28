//! Posts in listings and on their own pages: text, flairs, thumbnails,
//! galleries, video and the media proxy.
use crate::render::render;
use crate::support::{assert_has, assert_lacks, assert_matches, assert_no_match, capture, captures, merge, now};
use serde_json::{Value, json};

fn base_post() -> Value {
    json!({
        "id": "abc123", "author": "tester", "created": now() - 120, "subreddit": "test", "title": "A text post",
        "domain": "self.test", "is_self": true, "selftext_html": "<p>Hello preview</p>", "ups": 42, "num_comments": 7,
        "gilded": 0, "url": "https://www.reddit.com/r/test/comments/abc123/a_text_post/",
        "permalink": "/r/test/comments/abc123/a_text_post/",
    })
}

/// A post in a listing of `subreddit`.
fn listed(post: Value, view: &str, subreddit: &str, locals: Value) -> String {
    let usual = json!({
        "posts": [{ "data": merge(base_post(), post) }], "currentUrl": format!("/r/test?view={view}"),
        "query": { "view": view, "sort": "hot" }, "subreddit": subreddit,
        "user": { "highResThumbnails": 1, "showNsfwThumbnails": 0 },
    });
    render("posts-partial", merge(usual, locals))
}

fn compact(post: Value) -> String {
    listed(post, "compact", "", json!({}))
}

fn card(post: Value) -> String {
    listed(post, "card", "", json!({}))
}

/// The post on its own page.
fn page_with(post: Value, locals: Value) -> String {
    let usual = json!({
        "data": { "post": merge(base_post(), post), "comments": [] }, "isSubbed": false,
        "user": { "username": "reader", "highResThumbnails": 1, "showNsfwThumbnails": 0 }, "query": {},
        "navSubscriptions": ["test"],
    });
    render("comments", merge(usual, locals))
}

fn page(post: Value) -> String {
    page_with(post, json!({}))
}

#[test]
fn text_posts_have_a_discussion_link_and_a_separate_inline_preview_control() {
    let html = compact(json!({}));
    for part in [
        "self-post-preview",
        "self-post-link",
        r#"href="/comments/abc123?"#,
        "self-post-expando",
        r#"aria-controls="abc123""#,
        r#"aria-expanded="false""#,
        r#"<div class="self-post-body self-text">"#,
        "<p>Hello preview</p>",
    ] {
        assert_has(&html, part);
    }
    // Nor is one mistaken for an off-site link.
    assert_lacks(&html, "link-preview");
    assert_lacks(&html, "external-action");
}

#[test]
fn an_empty_post_keeps_the_discussion_link_but_has_no_expando() {
    let html = compact(json!({ "selftext_html": null }));
    assert_has(&html, "self-post-link");
    assert_lacks(&html, "self-post-expando");
    assert_lacks(&html, "self-post-body");
}

#[test]
fn a_crosspost_shows_its_parents_text_while_linking_to_the_local_post() {
    let html = compact(json!({
        "is_self": false, "selftext_html": null,
        "crosspost_parent_list": [{
            "is_self": true, "selftext_html": "<p>Parent preview</p>", "over_18": true,
            "url": "https://www.reddit.com/r/source/comments/parent/source_post/",
        }],
    }));
    for part in [
        "self-post-link",
        r#"href="/comments/abc123?"#,
        "Reveal NSFW text",
        r#"id="preview_text_abc123" hidden"#,
        "<p>Parent preview</p>",
    ] {
        assert_has(&html, part);
    }
}

#[test]
fn link_posts_keep_their_body_text_in_card_view() {
    let html = card(json!({
        "is_self": false, "post_hint": "link", "domain": "example.com", "url": "https://example.com/story",
        "selftext_html": "<p>Link-post body</p>",
    }));
    assert_has(&html, "<p>Link-post body</p>");
}

#[test]
fn a_link_post_with_no_post_hint_is_a_link() {
    let html = compact(json!({
        "is_self": false, "selftext_html": null, "domain": "bhphotovideo.com",
        "url": "https://www.bhphotovideo.com/c/product/1234", "thumbnail": "default",
    }));
    assert_has(&html, "link-preview");
    assert_has(&html, r#"href="https://www.bhphotovideo.com/c/product/1234""#);
    assert_has(&html, "external-action");
}

#[test]
fn inline_images_in_previews_load_lazily() {
    let url = "https://i.redd.it/example.png";
    let html = compact(json!({ "selftext_html": format!(r#"<p><a href="{url}">{url}</a></p>"#) }));
    assert_has(&html, r#"loading="lazy""#);
    assert_has(&html, r#"decoding="async""#);
}

#[test]
fn an_images_link_stays_when_it_has_words_of_its_own() {
    let links = concat!(
        r#"<a href="https://i.redd.it/example.png">my <b>photo</b></a>"#,
        r#"<a href="https://i.redd.it/example.png">my photo</a>"#,
    );
    assert_has(&compact(json!({ "selftext_html": format!("<p>{links}</p>") })), links);
}

#[test]
fn listings_number_posts_from_the_page_offset_and_print_old_reddit_scores() {
    let query = json!({ "query": { "view": "compact", "sort": "hot", "count": "25" } });
    let html = listed(json!({ "score": 12403, "ups": 12403 }), "compact", "", query);
    assert_has(&html, r#"<span class="rank d-only">26</span>"#);
    assert_has(&html, r#"<span class="score">12.4k</span>"#);
}

#[test]
fn mixed_feeds_credit_the_community_and_link_the_comments() {
    let html = listed(json!({}), "compact", "all", json!({}));
    assert_has(&html, "submitted <time");
    assert_has(&html, r#"<a class="author" href="https://www.reddit.com/user/tester">tester</a>"#);
    assert_has(&html, r#"to <a class="subreddit" href="/r/test?view=compact">r/test</a>"#);
    assert_matches(&html, r#"<a class="comments" href="/comments/abc123\?[^"]*">7 comments</a>"#);
    assert_lacks(&listed(json!({}), "compact", "test", json!({})), r#"class="subreddit""#);
}

#[test]
fn media_and_text_posts_have_an_expando_button_but_not_links() {
    let image = compact(json!({
        "is_self": false, "post_hint": "image", "url": "https://i.redd.it/example.png",
        "thumbnail": "https://b.thumbs.redditmedia.com/example.jpg",
    }));
    assert_has(&compact(json!({})), r#"class="expando-button d-only selftext""#);
    assert_has(&image, r#"class="expando-button d-only image""#);
    assert_has(&image, r#"aria-controls="abc123" aria-expanded="false""#);
    let link = compact(json!({ "is_self": false, "post_hint": "link", "url": "https://example.com/story" }));
    assert_lacks(&link, "expando-button");
}

#[test]
fn a_coloured_flair_keeps_its_colour_for_the_desktop_label() {
    let html = compact(json!({
        "link_flair_text": "Discussion", "link_flair_background_color": "#46d160", "link_flair_text_color": "dark",
    }));
    assert_has(
        &html,
        r#"<span class="linkflairlabel d-only is-dark" title="Discussion" style="--flair-color:#46d160">Discussion</span>"#,
    );
}

#[test]
fn a_flair_in_parts_draws_its_text_and_its_emoji() {
    let html = compact(json!({
        "link_flair_type": "richtext",
        "link_flair_richtext": [
            { "e": "emoji", "a": ":cat:", "u": "https://emoji.redditmedia.com/cat.png" },
            { "e": "text", "t": " Q&amp;A" },
            { "e": "emoji", "a": ":x:", "u": "javascript:alert(1)" },
        ],
        "link_flair_background_color": "#46d160", "link_flair_text_color": "light",
    }));
    assert_has(
        &html,
        r#"<span class="linkflairlabel d-only is-light" title="Q&amp;A" style="--flair-color:#46d160">Q&amp;A</span>"#,
    );
    assert_has(
        &html,
        r#"<span class="m-flair m-only is-light" style="background-color:#46d160"><img class="m-flair-emoji" src="https://emoji.redditmedia.com/cat.png" alt=":cat:" loading="lazy"> Q&amp;A</span>"#,
    );
    let plain = compact(json!({ "link_flair_text": "Plain" }));
    assert_has(&plain, r#"<span class="linkflairlabel d-only is-plain" title="Plain">Plain</span>"#);
}

#[test]
fn posts_that_were_edited_or_given_awards_are_marked() {
    let html = card(json!({ "edited": now() - 7200, "gilded": 2 }));
    assert_has(&html, "* (last edited 2 hours ago)</span>");
    assert_has(&html, r#"<span class="gilded-stamp" title="gilded 2 times">★2</span>"#);
    assert_has(&html, r#"<span class="action-chip gilded" aria-label="2 awards">2 ☆</span>"#);
    assert_has(&compact(json!({ "gilded": 1 })), r#"<span class="gilded-stamp" title="gilded 1 time">★</span>"#);
}

fn gallery(changes: Value) -> Value {
    let gallery = json!({
        "is_self": false, "selftext_html": null, "is_gallery": true, "domain": "reddit.com",
        "url": "https://www.reddit.com/gallery/abc123",
        "thumbnail": "https://b.thumbs.redditmedia.com/gallery.jpg",
        "gallery_data": { "items": [{ "media_id": "first", "id": 1 }, { "media_id": "second", "id": 2 }] },
        // Reddit can leave a gallery item out of media_metadata (issue #41).
        "media_metadata": { "first": { "status": "valid", "e": "Image", "m": "image/png" } },
    });
    merge(gallery, changes)
}

#[test]
fn links_keep_http_and_https_urls_and_drop_any_other_schemes_href() {
    let link = |url: &str| json!({ "is_self": false, "domain": "example.com", "post_hint": "link", "url": url });
    let url = "https://example.com/a?b=1";
    for html in [card(link(url)), page(link(url))] {
        assert_has(&html, r#"href="https://example.com/a?b=1""#);
    }
    for url in
        ["javascript:alert(1)", " JaVa\tScRiPt:alert(1)", "data:text/html,<script>alert(1)</script>", "vbscript:x"]
    {
        for html in [card(link(url)), compact(link(url)), page(link(url))] {
            assert_no_match(&html, r#"(?i)href="\s*(javascript|data|vbscript):"#);
            assert_lacks(&html, r#"alert(1)""#);
        }
    }
}

#[test]
fn galleries_render_when_the_metadata_leaves_out_an_item() {
    for html in [compact(gallery(json!({}))), page(gallery(json!({})))] {
        assert_has(&html, r#"src="https://i.redd.it/first.png""#);
        assert_has(&html, r#"src="https://i.redd.it/second.jpg""#);
        assert_has(&html, "1 of 2");
    }
}

#[test]
fn a_gallery_takes_its_frames_shape_from_the_first_picture_until_it_loads() {
    let first = json!({
        "status": "valid", "m": "image/png", "s": { "x": 1600, "y": 900 },
        "p": [{ "u": "https://preview.redd.it/first.png?width=108", "x": 108 }],
    });
    assert_has(&card(gallery(json!({ "media_metadata": { "first": first } }))), "--media-ratio:1.7778;");
}

#[test]
fn a_gallery_with_no_items_is_a_plain_post() {
    let empty = || gallery(json!({ "gallery_data": null, "media_metadata": null }));
    let listing = compact(empty());
    assert_lacks(&listing, r#"class="gallery""#);
    assert_lacks(&listing, "expando-button");
    assert_lacks(&page(empty()), r#"class="gallery""#);
}

const WIDTHS: [u32; 6] = [108, 216, 320, 640, 960, 1080];

fn copy(id: &str, width: u32) -> String {
    format!("https://preview.redd.it/{id}.jpg?width={width}&amp;s=x")
}

fn preview(widths: &[u32]) -> Value {
    let copies: Vec<Value> =
        widths.iter().map(|width| json!({ "url": copy("full", *width), "width": width, "height": width })).collect();
    let source = json!({ "url": "https://preview.redd.it/full.jpg?s=x", "width": 4000, "height": 4000 });
    json!({ "images": [{ "source": source, "resolutions": copies }] })
}

fn image(changes: Value) -> Value {
    let image = json!({
        "is_self": false, "selftext_html": null, "post_hint": "image", "domain": "i.redd.it",
        "url": "https://i.redd.it/full.jpg", "thumbnail": "https://b.thumbs.redditmedia.com/small.jpg",
        "preview": preview(&WIDTHS),
    });
    merge(image, changes)
}

/// The <img> in the post's thumbnail box, not the one it expands to.
fn thumbnail_in(html: &str) -> String {
    capture(html, r#"<div class="media-preview[^>]*>(?:<a [^>]*>)?(<img[^>]*>)"#)
}

fn thumbnail(post: Value) -> String {
    thumbnail_in(&compact(post))
}

fn src(image: &str) -> String {
    capture(image, r#" src="([^"]*)""#)
}

/// The widths a srcset offers, each as named and as it is.
fn offered(image: &str) -> Vec<String> {
    captures(image, r"width=(\d+&amp;s=x \d+)w").into_iter().map(|copy| copy.replace("&amp;s=x", "")).collect()
}

#[test]
fn thumbnails_offer_the_copies_they_can_use_never_the_full_size_image() {
    let copies: Vec<Value> = WIDTHS.iter().map(|width| json!({ "u": copy("first", *width), "x": width })).collect();
    let first = json!({ "status": "valid", "m": "image/png", "p": copies });
    for post in [
        image(json!({})),
        image(json!({ "thumbnail": "image" })),
        image(json!({ "thumbnail": "" })),
        image(json!({ "post_hint": "link", "url": "https://example.com/story", "domain": "example.com" })),
        gallery(json!({ "media_metadata": { "first": first } })),
    ] {
        let html = thumbnail(post);
        assert_has(&src(&html), "width=216&amp;s=x");
        assert_eq!(offered(&html), ["108 108", "216 216", "320 320", "640 640"]);
        assert_has(&html, r#"sizes="(max-width: 767px) 160px, 70px""#);
    }
}

#[test]
fn thumbnails_use_what_there_is_when_reddit_has_few_copies_or_none() {
    let only = |widths: &[u32]| thumbnail(image(json!({ "preview": preview(widths) })));
    assert_eq!(offered(&only(&[108, 216])), ["108 108", "216 216"]);
    assert_has(&src(&only(&[108])), "width=108");
    assert_lacks(&only(&[108]), "srcset");
    assert_eq!(src(&only(&[])), "https://preview.redd.it/full.jpg?s=x");
    let unpreviewed = thumbnail(image(json!({ "preview": null })));
    assert_eq!(src(&unpreviewed), "https://b.thumbs.redditmedia.com/small.jpg");
    assert_eq!(src(&thumbnail(gallery(json!({})))), "https://i.redd.it/first.png");
}

#[test]
fn thumbnails_stay_small_with_high_resolution_off() {
    let low = |post: Value| {
        let locals = json!({ "user": { "highResThumbnails": 0, "showNsfwThumbnails": 0 } });
        thumbnail_in(&listed(post, "compact", "test", locals))
    };
    assert_eq!(src(&low(image(json!({})))), "https://b.thumbs.redditmedia.com/small.jpg");
    let unnamed = low(image(json!({ "thumbnail": "image" })));
    assert_has(&src(&unnamed), "width=216");
    assert_lacks(&unnamed, "srcset");
}

#[test]
fn nsfw_and_spoiler_images_stay_covered() {
    let (nsfw, spoiler) = (json!({ "over_18": true }), json!({ "spoiler": true }));
    assert_eq!(src(&thumbnail(image(nsfw.clone()))), "/nsfw.svg");
    assert_eq!(src(&thumbnail(image(json!({ "thumbnail": "spoiler", "spoiler": true })))), "/spoiler.svg");
    assert_eq!(src(&thumbnail(gallery(nsfw.clone()))), "/nsfw.svg");
    assert_eq!(src(&thumbnail(gallery(spoiler.clone()))), "/spoiler.svg");

    // On the post's own page too, whose thumbnail is old reddit's.
    let own = |changes: Value| capture(&page(gallery(changes)), r#"<img src="([^"]*)" alt="">"#);
    assert_eq!(own(nsfw.clone()), "/nsfw.svg");
    assert_eq!(own(spoiler.clone()), "/spoiler.svg");
    assert_eq!(own(json!({})), "https://i.redd.it/first.png");

    // And in card view, where the image itself would show.
    assert_matches(&card(image(nsfw)), r#"<div class="spoiler" id="spoiler_abc123"[^>]*><h2>nsfw</h2>"#);
    assert_matches(&card(image(spoiler)), r#"<div class="spoiler" id="spoiler_abc123"[^>]*><h2>spoiler</h2>"#);
}

#[test]
fn a_link_posts_image_on_its_page_opens_the_link() {
    let story = json!({ "post_hint": "link", "url": "https://example.com/story", "domain": "example.com" });
    let html = page(image(story));
    assert_matches(
        &html,
        r#"<a href="https://example\.com/story" aria-label="Open example\.com"><img src="[^"]+" alt=""></a>"#,
    );
    // Nothing stands in for media without a picture.
    let empty = page(gallery(json!({ "gallery_data": { "items": [] }, "thumbnail": "" })));
    assert_lacks(&empty, r#"class="link-preview""#);
}

#[test]
fn a_videos_larger_poster_loads_only_once_its_post_is_open() {
    let video = || {
        image(json!({
            "post_hint": "hosted:video", "url": "https://v.redd.it/clip",
            "secure_media": { "reddit_video": { "fallback_url": "https://v.redd.it/clip/DASH_720.mp4" } },
        }))
    };
    let player = |html: &str| capture(html, r#"(<video class="expanded-video"[^>]*>)"#);
    let listing = compact(video());
    assert_matches(&capture(&listing, r#"(<video class="preview-video"[^>]*>)"#), r#" poster="[^"]*width=320&"#);
    let closed = player(&listing);
    assert_matches(&closed, r#" data-poster="[^"]*width=1080&"#);
    assert_lacks(&closed, " poster=");
    assert_lacks(&closed, "--video-width");
    let open = player(&card(video()));
    assert_matches(&open, r#" poster="[^"]*width=1080&"#);
    assert_lacks(&open, "data-poster");
}

/// An attribute or style that loads media from one of Reddit's hosts.
const DIRECT_MEDIA: &str = r#"(?:src|poster|data-[a-z-]+)="https?://[^"]*(?:redd\.it|redditmedia\.com|redditstatic\.com)|url\((?:&quot;|")?https?://[^)]*(?:redd\.it|redditmedia\.com|redditstatic\.com)"#;

fn proxied() -> Value {
    json!({ "proxyMedia": true })
}

fn picture() -> Value {
    json!({
        "is_self": false, "selftext_html": null, "post_hint": "image", "domain": "i.redd.it",
        "url": "https://i.redd.it/example.png", "thumbnail": "https://b.thumbs.redditmedia.com/example.jpg",
        "preview": { "images": [{
            "source": { "url": "https://preview.redd.it/example.png?width=1080&amp;s=big", "width": 1080, "height": 720 },
            "resolutions": [{ "url": "https://preview.redd.it/example.png?width=640&amp;s=small", "width": 640, "height": 427 }],
        }] },
    })
}

fn clip() -> Value {
    json!({
        "is_self": false, "selftext_html": null, "post_hint": "hosted:video", "is_video": true, "domain": "v.redd.it",
        "url": "https://v.redd.it/clip",
        "secure_media": { "reddit_video": {
            "hls_url": "https://v.redd.it/clip/HLSPlaylist.m3u8?a=1&amp;v=1",
            "dash_url": "https://v.redd.it/clip/DASHPlaylist.mpd?a=1&amp;v=1",
            "fallback_url": "https://v.redd.it/clip/DASH_720.mp4?source=fallback",
            "scrubber_media_url": "https://v.redd.it/clip/DASH_96.mp4", "width": 1280, "height": 720,
        } },
        "preview": { "images": [{
            "source": { "url": "https://external-preview.redd.it/poster.png?width=1280&amp;s=sig", "width": 1280, "height": 720 },
            "resolutions": [],
        }] },
    })
}

#[test]
fn the_proxy_loads_images_through_reddont_but_keeps_the_media_pages_link() {
    let own_page = page_with(picture(), proxied());
    let views = ["compact", "card"].map(|view| listed(picture(), view, "test", proxied()));
    for html in views.iter().chain([&own_page]) {
        assert_has(html, r#"src="/proxy/i.redd.it/example.png""#);
        assert_has(html, r#"href="/media/https://i.redd.it/example.png""#);
        assert_no_match(html, DIRECT_MEDIA);
    }
    assert_has(&own_page, r#"src="/proxy/preview.redd.it/example.png?width=640&amp;s=small""#);
    // Off, the same pages still load from Reddit.
    assert_matches(&listed(picture(), "card", "test", json!({})), DIRECT_MEDIA);
    assert_matches(&page(clip()), DIRECT_MEDIA);
}

#[test]
fn the_proxy_loads_hosted_video_its_manifests_and_its_poster_through_reddont() {
    let listing = listed(clip(), "card", "test", proxied());
    for html in [&listing, &page_with(clip(), proxied())] {
        for part in [
            r#"data-dash-url="/proxy/v.redd.it/clip/DASHPlaylist.mpd?a=1&amp;v=1""#,
            r#"data-hls-url="/proxy/v.redd.it/clip/HLSPlaylist.m3u8?a=1&amp;v=1""#,
            r#"data-fallback-url="/proxy/v.redd.it/clip/DASH_720.mp4?source=fallback""#,
            r#"poster="/proxy/external-preview.redd.it/poster.png?width=1280&amp;s=sig""#,
        ] {
            assert_has(html, part);
        }
        if html.contains(r#"class="post""#) {
            assert_has(html, r#"style="--video-width:1280;--video-height:720""#);
        }
        assert_no_match(html, DIRECT_MEDIA);
    }
}

#[test]
fn the_proxy_loads_galleries_avatars_community_icons_and_inline_images_through_reddont() {
    let html = listed(gallery(json!({})), "card", "test", proxied());
    for part in [
        r#"src="/proxy/i.redd.it/first.png""#,
        r#"src="/proxy/i.redd.it/second.jpg""#,
        r#"href="/media/https://i.redd.it/first.png""#,
        r#"src="/proxy/www.redditstatic.com/avatars/defaults/v2/avatar_default_"#,
    ] {
        assert_has(&html, part);
    }
    assert_no_match(&html, DIRECT_MEDIA);
    assert_no_match(&page_with(gallery(json!({})), proxied()), DIRECT_MEDIA);

    let icon = "styles.redditmedia.com/t5_x/styles/communityIcon_abc.png?width=256&amp;s=sig";
    let detail = json!({ "sr_detail": { "community_icon": format!("https://{icon}") } });
    assert_has(&listed(detail, "card", "all", proxied()), &format!(r#"src="/proxy/{icon}""#));

    let inline = "https://preview.redd.it/inline.png?width=640&amp;s=x";
    let imgur = "https://i.imgur.com/elsewhere.png";
    let text = format!(r#"<p><a href="{inline}">{inline}</a> <a href="{imgur}">{imgur}</a></p>"#);
    let html = listed(json!({ "selftext_html": text }), "compact", "test", proxied());
    let local = "/proxy/preview.redd.it/inline.png?width=640&amp;s=x";
    assert_has(&html, &format!(r#"<a href="{local}"><img class="inline" src="{local}""#));
    assert_has(&html, &format!(r#"<img class="inline" src="{imgur}""#));
}

#[test]
fn the_proxy_shows_the_full_size_media_page_through_reddont() {
    let media = |url: &str| render("media", json!({ "url": url, "proxyMedia": true }));
    let image = media("https://i.redd.it/photo.JPG");
    assert_has(&image, r#"<img class="media-maximized" src="/proxy/i.redd.it/photo.JPG""#);
    let video = media("https://v.redd.it/clip/DASH_720.mp4");
    assert_has(&video, r#"<video class="media-maximized" src="/proxy/v.redd.it/clip/DASH_720.mp4""#);
}
