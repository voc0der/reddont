//! Links in Reddit's comment and post HTML that point at Reddit itself open
//! the same thing in reddont: a post, a comment thread, a community, or a
//! share link, which /r/:subreddit/s/:shareId resolves. Reddit's own relative
//! links (/r/x/comments/...) map the same way; every other link is untouched.
//! A link to Reddit pasted into a search box opens the same way.
use regex::{Captures, Regex};
use std::sync::LazyLock;
use url::Url;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is valid")
}

static REDDIT_HOST: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?:[a-z0-9-]+\.)*reddit\.com$"));
/// /r/x/comments/id/slug/comment_id, also /comments/id/_/comment_id and
/// /r/x/comments/id/comment/comment_id as new reddit writes them.
static POST_PATH: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^(?i)/(?:(?:r|u|user)/[^/]+/)?comments/([a-z0-9]+)(?:/[^/]*(?:/([a-z0-9]+))?)?/?$"));
static SHARE_PATH: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?i)/r/([a-z0-9_]{1,21})/s/([a-z0-9]{1,32})/?$"));
static COMMUNITY_PATH: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?i)/r/([a-z0-9_]{1,21}(?:\+[a-z0-9_]{1,21})*)/?$"));
static SHORT_PATH: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?i)/([a-z0-9]+)/?$"));
static ANCHOR: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?i)(<a\s+(?:[^>]*?\s)?href=")([^"]*)""#));

/// The reddont path for a link to Reddit. Paths hold only letters, digits, _,
/// + and /, so they are safe inside an HTML attribute.
pub fn local_reddit_path(href: &str) -> Option<String> {
    let base = Url::parse("https://www.reddit.com").ok()?;
    local_path(&base.join(&href.replace("&amp;", "&")).ok()?)
}

/// The reddont path for a link to Reddit in a search box, with or without its
/// https://. Anything else there, such as "r/test", is text to search for.
pub fn pasted_reddit_path(text: &str) -> Option<String> {
    let link = text.trim();
    let url = if link.contains("://") { Url::parse(link) } else { Url::parse(&format!("https://{link}")) };
    local_path(&url.ok()?)
}

fn local_path(url: &Url) -> Option<String> {
    if !matches!(url.scheme(), "https" | "http") {
        return None;
    }
    let host = url.host_str()?;
    let path = url.path();
    if host == "redd.it" {
        return SHORT_PATH.captures(path).map(|short| format!("/comments/{}", &short[1]));
    }
    if !REDDIT_HOST.is_match(host) {
        return None;
    }
    if let Some(post) = POST_PATH.captures(path) {
        return Some(match post.get(2) {
            Some(comment) => format!("/comments/{}/comment/{}", &post[1], comment.as_str()),
            None => format!("/comments/{}", &post[1]),
        });
    }
    if let Some(share) = SHARE_PATH.captures(path) {
        return Some(format!("/r/{}/s/{}", &share[1], &share[2]));
    }
    COMMUNITY_PATH.captures(path).map(|community| format!("/r/{}", &community[1]))
}

/// Rewrites each anchor's href in Reddit's rendered HTML (body_html,
/// selftext_html) that `local_reddit_path` maps.
pub fn localize_reddit_links(html: &str) -> String {
    ANCHOR
        .replace_all(html, |anchor: &Captures| match local_reddit_path(&anchor[2]) {
            Some(path) => format!("{}{path}\"", &anchor[1]),
            None => anchor[0].to_string(),
        })
        .into_owned()
}
