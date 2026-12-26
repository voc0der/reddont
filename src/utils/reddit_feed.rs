//! Recreates the Atom documents Reddit serves at /r/<sub>/<sort>.rss and
//! /comments/<id>.rss, built from the JSON listings reddont already fetches, so
//! feed consumers can poll reddont instead of hammering reddit.com directly.
use super::reddit_html::decode;
use crate::js::{self, Json, encode_component, number, show, truthy};
use jiff::Timestamp;
use serde_json::Value;

const REDDIT_BASE: &str = "https://www.reddit.com";
const REDDIT_ICON: &str = "https://www.redditstatic.com/icon.png/";

/// Escaping applied *inside* `<content type="html">`, before the whole blob is
/// XML escaped. Reddit double-escapes the same way (&amp;quot; in raw feed
/// bytes).
fn escape_html(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            // Not allowed in XML at all.
            '\0'..='\x08' | '\x0B' | '\x0C' | '\x0E'..='\x1F' => {}
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

pub fn escape_xml(value: &str) -> String {
    escape_html(value).replace('\'', "&apos;")
}

/// Reddit's timestamps are epoch seconds; without a usable one, it's now.
pub fn feed_date(seconds: Option<f64>) -> String {
    let date = seconds.and_then(js::date).unwrap_or_else(Timestamp::now);
    date.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}

fn is_web_url(url: &str) -> bool {
    let url = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    url.starts_with("http://") || url.starts_with("https://")
}

fn reddit_url(value: &Value) -> String {
    reddit_link(value.as_str().unwrap_or(""))
}

fn reddit_link(path: &str) -> String {
    if path.is_empty() || is_web_url(path) {
        return path.to_string();
    }
    format!("{REDDIT_BASE}{}{path}", if path.starts_with('/') { "" } else { "/" })
}

/// Reddit JSON returns preview/media urls with HTML-encoded separators.
fn decode_url(value: &Value) -> String {
    value.as_str().unwrap_or("").replace("&amp;", "&")
}

fn submission_data(post: &Value) -> Option<&Value> {
    let data = if post.at("data").is_object() { post.at("data") } else { post };
    data.is_object().then_some(data)
}

fn or<'a>(first: &'a Value, second: &'a Value) -> &'a Value {
    if truthy(first) { first } else { second }
}

fn author_of(data: &Value) -> String {
    if data.is("author") { show(data.at("author")) } else { "[deleted]".into() }
}

fn author_url(author: &str) -> String {
    format!("{REDDIT_BASE}/user/{}", encode_component(author))
}

fn feed_thumbnail(post: &Value) -> String {
    if let Some(preview) = post.at("preview").items("images").first().filter(|preview| truthy(preview)) {
        let best = preview.items("resolutions").last().map_or(&js::NULL, |best| best.at("url"));
        let url = decode_url(or(best, preview.at("source").at("url")));
        if !url.is_empty() {
            return url;
        }
    }
    match post.at("thumbnail").as_str() {
        Some(thumbnail) if is_web_url(thumbnail) => thumbnail.replace("&amp;", "&"),
        _ => String::new(),
    }
}

fn author_link(author: &str) -> String {
    format!(r#"<a href="{}"> /u/{} </a>"#, escape_html(&author_url(author)), escape_html(author))
}

fn submitted_by_html(post: &Value) -> String {
    let permalink = reddit_url(post.at("permalink"));
    let link = reddit_url(or(post.at("url_overridden_by_dest"), post.at("url")));
    let link = if link.is_empty() { &permalink } else { &link };
    [
        " submitted by ".to_string(),
        author_link(&author_of(post)),
        "<br/>".into(),
        format!(r#"<span><a href="{}">[link]</a></span>"#, escape_html(link)),
        format!(r#"<span><a href="{}">[comments]</a></span>"#, escape_html(&permalink)),
    ]
    .join(" ")
}

fn submission_content_html(post: &Value) -> String {
    let submitted = submitted_by_html(post);
    if let Some(html) = post.text("selftext_html") {
        return format!("{}{submitted}", decode(html));
    }
    let thumbnail = feed_thumbnail(post);
    if thumbnail.is_empty() {
        return submitted;
    }
    let title = escape_html(&show(post.at("title")));
    [
        "<table> <tr><td>".to_string(),
        format!(r#"<a href="{}">"#, escape_html(&reddit_url(post.at("permalink")))),
        format!(r#"<img src="{}" alt="{title}" title="{title}" />"#, escape_html(&thumbnail)),
        "</a>".into(),
        "</td><td>".into(),
        submitted,
        "</td></tr></table>".into(),
    ]
    .join(" ")
}

pub struct Entry {
    pub id: String,
    pub title: String,
    pub author: String,
    pub link: String,
    pub category: String,
    pub thumbnail: String,
    pub content: String,
    pub created: Option<f64>,
}

fn created(data: &Value) -> Option<f64> {
    let created = number(data.at("created_utc"));
    (data.has("created_utc") && created.is_finite()).then_some(created)
}

pub fn submission_entry(post: &Value) -> Option<Entry> {
    let data = submission_data(post)?;
    Some(Entry {
        id: match (data.text("name"), data.is("id")) {
            (Some(name), _) => name.to_string(),
            (None, true) => format!("t3_{}", show(data.at("id"))),
            (None, false) => reddit_url(data.at("permalink")),
        },
        title: show(data.at("title")),
        author: author_of(data),
        link: reddit_url(data.at("permalink")),
        category: show(data.at("subreddit")),
        thumbnail: feed_thumbnail(data),
        content: submission_content_html(data),
        created: created(data),
    })
}

fn comment_content_html(comment: &Value, submission_title: &str) -> String {
    let permalink = reddit_url(comment.at("permalink"));
    let thread = reddit_url(comment.at("link_permalink"));
    let thread = if thread.is_empty() { &permalink } else { &thread };
    // Feed entries carry HTML: Reddit's own rendering of the comment, or its
    // text escaped here, as every other value below is.
    let body = match comment.text("body_html") {
        Some(html) => decode(html),
        None => format!(r#"<div class="md"><p>{}</p></div>"#, escape_html(&show(comment.at("body")))),
    };
    [
        body,
        " submitted by ".into(),
        author_link(&author_of(comment)),
        format!(r#"to <a href="{}">{}</a>"#, escape_html(thread), escape_html(submission_title)),
        "<br/>".into(),
        format!(r#"<span><a href="{}">[link]</a></span>"#, escape_html(&permalink)),
    ]
    .join(" ")
}

fn comment_entry(comment: &Value, submission_title: &str) -> Option<Entry> {
    let data = submission_data(comment).filter(|data| data.is("id"))?;
    let author = author_of(data);
    Some(Entry {
        id: data.text("name").map_or_else(|| format!("t1_{}", show(data.at("id"))), String::from),
        title: format!("/u/{author} on {submission_title}").trim().to_string(),
        author,
        link: reddit_url(data.at("permalink")),
        category: show(data.at("subreddit")),
        thumbnail: String::new(),
        content: comment_content_html(data, submission_title),
        created: created(data),
    })
}

/// Reddit's comment feed is flat; listings nest replies under `data.replies`.
pub fn flatten_comments(children: &[Value]) -> Vec<&Value> {
    let mut out = Vec::new();
    for child in children {
        if !truthy(child) || child.at("kind") == "more" {
            continue;
        }
        out.push(child);
        let data = or(child.at("data"), child);
        out.extend(flatten_comments(data.at("replies").at("data").items("children")));
    }
    out
}

fn category_tag(category: &str) -> String {
    let category = escape_xml(category);
    format!(r#"<category term="{category}" label="r/{category}"/>"#)
}

fn render_entry(entry: &Entry) -> String {
    let mut lines = vec![
        "<entry>".to_string(),
        "<author>".into(),
        format!("<name>/u/{}</name>", escape_xml(&entry.author)),
        format!("<uri>{}</uri>", escape_xml(&author_url(&entry.author))),
        "</author>".into(),
    ];
    if !entry.category.is_empty() {
        lines.push(category_tag(&entry.category));
    }
    lines.push(format!(r#"<content type="html">{}</content>"#, escape_xml(&entry.content)));
    lines.push(format!("<id>{}</id>", escape_xml(&entry.id)));
    if !entry.thumbnail.is_empty() {
        lines.push(format!(r#"<media:thumbnail url="{}"/>"#, escape_xml(&entry.thumbnail)));
    }
    lines.push(format!(r#"<link href="{}"/>"#, escape_xml(&entry.link)));
    lines.push(format!("<updated>{}</updated>", feed_date(entry.created)));
    lines.push(format!("<published>{}</published>", feed_date(entry.created)));
    lines.push(format!("<title>{}</title>", escape_xml(&entry.title)));
    lines.push("</entry>".into());
    lines.join("\n")
}

#[derive(Default)]
struct Feed {
    id: String,
    title: String,
    subtitle: String,
    category: String,
    self_url: String,
    alternate_url: String,
    logo: String,
    entries: Vec<Entry>,
}

fn render_atom_feed(feed: Feed) -> String {
    let mut lines = vec![
        r#"<?xml version="1.0" encoding="UTF-8"?>"#.to_string(),
        r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:media="http://search.yahoo.com/mrss/">"#.into(),
    ];
    if !feed.category.is_empty() {
        lines.push(category_tag(&feed.category));
    }
    let latest =
        feed.entries.iter().filter_map(|entry| entry.created).filter(|created| *created > 0.0).reduce(f64::max);
    lines.push(format!("<updated>{}</updated>", feed_date(latest)));
    lines.push(format!("<icon>{}</icon>", escape_xml(REDDIT_ICON)));
    lines.push(format!("<id>{}</id>", escape_xml(&feed.id)));
    if !feed.self_url.is_empty() {
        lines.push(format!(r#"<link rel="self" href="{}" type="application/atom+xml"/>"#, escape_xml(&feed.self_url)));
    }
    lines.push(format!(r#"<link rel="alternate" href="{}" type="text/html"/>"#, escape_xml(&feed.alternate_url)));
    if !feed.logo.is_empty() {
        lines.push(format!("<logo>{}</logo>", escape_xml(&feed.logo)));
    }
    if !feed.subtitle.is_empty() {
        lines.push(format!("<subtitle>{}</subtitle>", escape_xml(&feed.subtitle)));
    }
    lines.push(format!("<title>{}</title>", escape_xml(&feed.title)));
    lines.extend(feed.entries.iter().map(render_entry));
    lines.push("</feed>".into());
    format!("{}\n", lines.join("\n"))
}

fn sort_title(sort: &str) -> String {
    match sort {
        "new" => "newest submissions".into(),
        sort => format!("{sort} submissions"),
    }
}

pub fn build_submissions_feed(posts: &[Value], subreddit: &str, sort: &str, about: &Value, self_url: &str) -> String {
    let community = if subreddit.is_empty() { String::new() } else { format!("/r/{subreddit}") };
    let is_multi = subreddit.contains('+');
    let title = sort_title(sort);
    render_atom_feed(Feed {
        id: format!("{community}/{sort}.rss"),
        title: if subreddit.is_empty() { title } else { format!("{title} : {subreddit}") },
        subtitle: if is_multi { String::new() } else { show(or(about.at("public_description"), about.at("title"))) },
        category: if is_multi { String::new() } else { subreddit.to_string() },
        self_url: self_url.to_string(),
        alternate_url: reddit_link(&format!("{community}/{sort}")),
        logo: if is_multi { String::new() } else { decode_url(or(about.at("icon_img"), about.at("community_icon"))) },
        entries: posts.iter().filter_map(submission_entry).collect(),
    })
}

pub fn build_comments_feed(submission: &Value, comments: &[Value], self_url: &str, id: &str) -> String {
    let data = submission_data(submission).unwrap_or(&js::NULL);
    let title = show(data.at("title"));
    render_atom_feed(Feed {
        id: format!("/comments/{id}.rss"),
        title: format!("comments for {}", if title.is_empty() { id } else { &title }),
        category: show(data.at("subreddit")),
        self_url: self_url.to_string(),
        alternate_url: match data.text("permalink") {
            Some(permalink) => reddit_link(permalink),
            None => reddit_link(&format!("/comments/{id}")),
        },
        entries: flatten_comments(comments).into_iter().filter_map(|comment| comment_entry(comment, &title)).collect(),
        ..Feed::default()
    })
}

pub fn build_search_feed(items: &[Value], query: &str, subreddit: &str, self_url: &str) -> String {
    let community = if subreddit.is_empty() { String::new() } else { format!("/r/{subreddit}") };
    let encoded = encode_component(query);
    let scope = if subreddit.is_empty() { String::new() } else { format!(" : {subreddit}") };
    render_atom_feed(Feed {
        id: format!("{community}/search.rss?q={encoded}"),
        title: format!("search results for \"{query}\"{scope}"),
        category: if subreddit.contains('+') { String::new() } else { subreddit.to_string() },
        self_url: self_url.to_string(),
        alternate_url: reddit_link(&format!("{community}/search?q={encoded}")),
        entries: items.iter().filter_map(submission_entry).collect(),
        ..Feed::default()
    })
}
