use crate::support::{assert_has, assert_lacks, assert_matches};
use reddont::utils::reddit_feed::{build_comments_feed, build_submissions_feed, feed_date, flatten_comments};
use reddont::utils::reddit_html::unescape_self_text;
use serde_json::{Value, json};

fn link_post() -> Value {
    json!({ "kind": "t3", "data": {
        "id": "1vi0whp",
        "name": "t3_1vi0whp",
        "author": "just_IT_guy",
        "subreddit": "buildapcsales",
        "title": "[CPU] AMD Ryzen 7 9850X3D - $439.99",
        "permalink": "/r/buildapcsales/comments/1vi0whp/cpu_amd_ryzen_7_9850x3d/",
        "url": "https://www.microcenter.com/product/706001/amd-ryzen-7-9850x3d",
        "created_utc": 1786217886,
        "thumbnail": "default",
    } })
}

/// The post with some of its data changed.
fn with(changes: Value) -> Value {
    let mut post = link_post();
    for (name, value) in changes.as_object().unwrap() {
        post["data"][name] = value.clone();
    }
    post
}

fn feed(posts: &[Value]) -> String {
    build_submissions_feed(posts, "buildapcsales", "new", &Value::Null, "")
}

#[test]
fn renders_a_reddit_shaped_atom_feed() {
    let about = json!({ "public_description": "pc sales" });
    let address = "https://reddont.local/api/v1/r/buildapcsales/new.rss";
    let xml = build_submissions_feed(&[link_post()], "buildapcsales", "new", &about, address);
    assert!(xml.starts_with(r#"<?xml version="1.0" encoding="UTF-8"?>"#));
    for part in [
        r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:media="http://search.yahoo.com/mrss/">"#,
        r#"<category term="buildapcsales" label="r/buildapcsales"/>"#,
        "<id>/r/buildapcsales/new.rss</id>",
        r#"<link rel="self" href="https://reddont.local/api/v1/r/buildapcsales/new.rss" type="application/atom+xml"/>"#,
        r#"<link rel="alternate" href="https://www.reddit.com/r/buildapcsales/new" type="text/html"/>"#,
        "<title>newest submissions : buildapcsales</title>",
        "<subtitle>pc sales</subtitle>",
        "<name>/u/just_IT_guy</name>",
        "<uri>https://www.reddit.com/user/just_IT_guy</uri>",
        "<id>t3_1vi0whp</id>",
        r#"<link href="https://www.reddit.com/r/buildapcsales/comments/1vi0whp/cpu_amd_ryzen_7_9850x3d/"/>"#,
        "<published>2026-08-08T19:38:06+00:00</published>",
    ] {
        assert_has(&xml, part);
    }
    assert!(xml.trim_end().ends_with("</feed>"));
}

#[test]
fn escapes_entry_content_as_html_inside_a_text_node() {
    let xml = feed(&[link_post()]);
    assert_has(&xml, r#"<content type="html">"#);
    // Markup inside content is escaped, exactly like Reddit's own feed.
    assert_has(&xml, "&lt;a href=&quot;https://www.reddit.com/user/");
    assert_has(&xml, "[link]&lt;/a&gt;");
    assert_has(&xml, "[comments]&lt;/a&gt;");
    assert_lacks(&xml, "<a href=");
}

#[test]
fn uses_the_preview_image_for_thumbnailed_posts() {
    let xml = feed(&[with(json!({
        "title": r#"RAIDMAX i802 "bundle" & cooler"#,
        "thumbnail": null,
        "preview": { "images": [{ "resolutions": [
            { "url": "https://preview.redd.it/a.jpeg?width=320&amp;s=abc" },
            { "url": "https://preview.redd.it/a.jpeg?width=640&amp;s=def" },
        ] }] },
    }))]);
    assert_has(&xml, r#"<media:thumbnail url="https://preview.redd.it/a.jpeg?width=640&amp;s=def"/>"#);
    assert_has(&xml, "&lt;table&gt;");
    // Titles are double-escaped inside content, matching Reddit.
    assert_has(&xml, "&amp;quot;bundle&amp;quot;");
}

#[test]
fn omits_subreddit_metadata_for_multireddits() {
    let about = json!({ "public_description": "should be ignored" });
    let xml = build_submissions_feed(&[link_post()], "buildapcsales+hardwareswap", "hot", &about, "");
    assert_has(&xml, "<id>/r/buildapcsales+hardwareswap/hot.rss</id>");
    assert_lacks(&xml, "should be ignored");
    assert_lacks(&xml, r#"<category term="buildapcsales+hardwareswap""#);
}

#[test]
fn renders_an_empty_but_valid_feed_with_no_posts() {
    let xml = feed(&[]);
    assert_has(&xml, "<title>newest submissions : buildapcsales</title>");
    assert_lacks(&xml, "<entry>");
}

fn comments() -> Vec<Value> {
    let reply = json!({ "kind": "t1", "data": {
        "id": "c2", "name": "t1_c2", "author": "bob", "body": "reply", "created_utc": 1786217950,
        "permalink": "/r/buildapcsales/comments/1vi0whp/a_deal/c2/",
    } });
    vec![json!({ "kind": "t1", "data": {
        "id": "c1", "name": "t1_c1", "author": "alice", "body": "top level",
        "body_html": "&lt;div&gt;top level&lt;/div&gt;", "created_utc": 1786217900,
        "permalink": "/r/buildapcsales/comments/1vi0whp/a_deal/c1/",
        "replies": { "data": { "children": [reply, { "kind": "more", "data": { "id": "_" } }] } },
    } })]
}

#[test]
fn flattens_nested_replies_and_skips_more_stubs() {
    let comments = comments();
    let ids: Vec<_> = flatten_comments(&comments).into_iter().map(|comment| &comment["data"]["id"]).collect();
    assert_eq!(ids, ["c1", "c2"]);
}

#[test]
fn renders_one_entry_per_comment() {
    let submission = json!({ "kind": "t3", "data": {
        "id": "1vi0whp", "title": "a deal", "subreddit": "buildapcsales",
        "permalink": "/r/buildapcsales/comments/1vi0whp/a_deal/",
    } });
    let address = "https://reddont.local/api/v1/comments/1vi0whp.rss";
    let xml = build_comments_feed(&submission, &comments(), address, "1vi0whp");
    for part in [
        "<id>/comments/1vi0whp.rss</id>",
        "<title>comments for a deal</title>",
        "<id>t1_c1</id>",
        "<id>t1_c2</id>",
        "<title>/u/alice on a deal</title>",
        // body_html arrives escaped from Reddit and is decoded before embedding.
        "&lt;div&gt;top level&lt;/div&gt;",
    ] {
        assert_has(&xml, part);
    }
}

#[test]
fn uses_the_community_icon_as_the_logo_and_a_plain_thumbnail_without_a_preview() {
    let post = with(json!({ "thumbnail": "https://b.thumbs.redditmedia.com/a.jpg?s=1&amp;w=2" }));
    let about = json!({ "icon_img": "https://styles.redditmedia.com/icon.png?a=1&amp;b=2" });
    let xml = build_submissions_feed(&[post], "buildapcsales", "hot", &about, "");
    assert_has(&xml, "<logo>https://styles.redditmedia.com/icon.png?a=1&amp;b=2</logo>");
    assert_has(&xml, r#"<media:thumbnail url="https://b.thumbs.redditmedia.com/a.jpg?s=1&amp;w=2"/>"#);
}

#[test]
fn skips_entries_that_are_not_usable_objects() {
    let xml = feed(&[Value::Null, json!("deleted"), link_post()]);
    assert_eq!(xml.matches("<entry>").count(), 1);

    let comments = [
        json!({ "kind": "t1", "data": { "body": "no id" } }),
        json!({ "kind": "t1", "data": { "id": "c9", "author": "carol" } }),
    ];
    let xml = build_comments_feed(&Value::Null, &comments, "", "1vi0whp");
    assert_eq!(xml.matches("<entry>").count(), 1);
    assert_has(&xml, "<title>comments for 1vi0whp</title>");
    assert!(flatten_comments(&[]).is_empty());
}

#[test]
fn names_an_entry_by_its_id_or_its_address_without_one() {
    let id_without = |fields: &[&str]| {
        let mut post = link_post();
        for field in fields {
            post["data"].as_object_mut().unwrap().remove(*field);
        }
        let entry = regex::Regex::new(r"<entry>[\s\S]*?<id>([^<]*)</id>").unwrap();
        entry.captures(&feed(&[post])).unwrap()[1].to_string()
    };
    assert_eq!(id_without(&["name"]), "t3_1vi0whp");
    let permalink = link_post()["data"]["permalink"].as_str().unwrap().to_string();
    assert_eq!(id_without(&["name", "id"]), format!("https://www.reddit.com{permalink}"));
}

#[test]
fn leaves_out_characters_xml_cant_hold() {
    let xml = feed(&[with(json!({ "title": "a\u{0}b\u{8}c\u{1f}d\te" }))]);
    assert_has(&xml, "<title>abcd\te</title>");
}

#[test]
fn uses_a_previews_source_without_smaller_copies_and_no_thumbnail_without_either() {
    let preview = |image: Value| feed(&[with(json!({ "preview": { "images": [image] } }))]);
    let source = preview(json!({ "source": { "url": "https://preview.redd.it/a.jpeg?s=1" }, "resolutions": [] }));
    assert_has(&source, r#"<media:thumbnail url="https://preview.redd.it/a.jpeg?s=1"/>"#);
    assert_lacks(&preview(json!({ "resolutions": [] })), "<media:thumbnail");
}

#[test]
fn formats_epoch_seconds_the_way_reddit_does() {
    assert_eq!(feed_date(Some(1786217886.0)), "2026-08-08T19:38:06+00:00");
}

#[test]
fn drops_fractions_of_a_second() {
    assert_eq!(feed_date(Some(1786217886.512)), "2026-08-08T19:38:06+00:00");
}

#[test]
fn falls_back_to_now_for_unusable_values() {
    assert_matches(&feed_date(None), r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\+00:00$");
}

#[test]
fn decodes_the_text_of_direct_submissions() {
    let mut post = json!({ "selftext_html": "&lt;p&gt;Direct body&lt;/p&gt;" });
    unescape_self_text(&mut post);
    assert_eq!(post["selftext_html"], "<p>Direct body</p>");
}

#[test]
fn decodes_crosspost_parents_nested_inside_listing_data() {
    let parent = json!({ "selftext_html": "&lt;p&gt;Parent body&lt;/p&gt;" });
    let mut post = json!({ "data": { "crosspost_parent_list": [parent] } });
    unescape_self_text(&mut post);
    assert_eq!(post["data"]["crosspost_parent_list"][0]["selftext_html"], "<p>Parent body</p>");
}
