//! A stand-in for Reddit that knows who's asking: what it answers depends on
//! the credential, as the names of the made-up ones say.
use crate::site::Site;
use crate::support::{merge, now, pairs};
use crate::web::{Reply, Sent};
use base64::Engine;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

pub const OWNER: i64 = 1;
pub const READER: i64 = 2;
pub const SECOND_OWNER: i64 = 3;

/// Accounts "owner", "reader" and "second_owner", each with an API key named
/// after it.
pub async fn site(settings: &[(&str, &str)]) -> Site {
    let site = Site::start(settings, reddit()).await;
    for username in ["owner", "reader", "second_owner"] {
        site.add_user(username, false);
    }
    site.run("UPDATE users SET apiKey = 'reddont_' || username", []);
    site.run("INSERT INTO subscriptions (user_id, subreddit) VALUES (2, 'test')", []);
    site
}

/// Saves a Reddit credential for the account, such as `{ "cookie": ... }`.
pub fn credential(site: &Site, id: i64, headers: Value) {
    let stored = (!headers.is_null()).then(|| headers.to_string());
    site.run("UPDATE users SET redditAuthHeaders = ? WHERE id = ?", (stored, id));
}

/// Lets the reader write to Reddit with this credential.
pub fn write_as(site: &Site, headers: Value) {
    credential(site, READER, headers);
    site.run("UPDATE users SET readOnly = 0 WHERE id = ?", [READER]);
}

/// What reddont asked Reddit for, but for OAuth apps' tokens.
pub fn asked(site: &Site) -> Vec<Sent> {
    site.web.sent().into_iter().filter(|sent| sent.url.path() != "/api/v1/access_token").collect()
}

pub fn writes(site: &Site) -> Vec<Sent> {
    asked(site).into_iter().filter(|sent| sent.method == "POST").collect()
}

pub fn form(sent: &Sent) -> BTreeMap<String, String> {
    pairs(&sent.body)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn paragraph(text: &str) -> String {
    format!("<div class=\"md\"><p>{}</p>\n</div>", escape(text))
}

fn thing(kind: &str, data: Value) -> Value {
    json!({ "kind": kind, "data": data })
}

fn with(thing: &Value, changes: Value) -> Value {
    json!({ "kind": thing["kind"], "data": merge(thing["data"].clone(), changes) })
}

fn post() -> Value {
    thing(
        "t3",
        json!({
            "id": "post1", "name": "t3_post1", "author": "poster", "title": "Authenticated feed", "subreddit": "test",
            "created": now() - 60, "created_utc": now() - 60, "num_comments": 1, "score": 10, "ups": 10, "is_self": true,
            "domain": "self.test", "permalink": "/r/test/comments/post1/discussion/",
            "url": "https://www.reddit.com/r/test/comments/post1/discussion/",
        }),
    )
}

/// Every credential signs in as this comment's author, so it offers edit and
/// delete. Listings entity-escape the text's source too.
fn comment() -> Value {
    thing(
        "t1",
        json!({
            "id": "c1", "name": "t1_c1", "parent_id": "t3_post1", "link_id": "t3_post1", "subreddit": "test",
            "author": "reader", "body_html": "&lt;p&gt;Fixture comment&lt;/p&gt;", "body": "Fixture comment &amp; source",
            "permalink": "/r/test/comments/post1/discussion/c1/", "ups": 3, "score": 3, "likes": false,
        }),
    )
}

/// What that account wrote: the comment, a text post, a link post, which has no
/// text to edit, and an archived text post, which Reddit won't edit.
fn own_thing(name: &str) -> Option<Value> {
    let own_post = with(
        &post(),
        json!({
            "id": "mine1", "name": "t3_mine1", "author": "reader", "title": "My own post",
            "selftext": "Original &lt;text&gt;",
            "selftext_html": "&lt;div class=&quot;md&quot;&gt;&lt;p&gt;Original&lt;/p&gt;&lt;/div&gt;",
            "permalink": "/r/test/comments/mine1/my_own_post/",
        }),
    );
    match name {
        "t1_c1" => Some(comment()),
        "t3_mine1" => Some(own_post),
        "t3_link1" => Some(with(
            &post(),
            json!({
                "id": "link1", "name": "t3_link1", "author": "reader", "is_self": false, "selftext": "",
                "domain": "example.org", "url": "https://example.org/", "permalink": "/r/test/comments/link1/a_link/",
            }),
        )),
        "t3_old1" => Some(with(&own_post, json!({ "id": "old1", "name": "t3_old1", "archived": true }))),
        _ => None,
    }
}

/// oauth.reddit.com sends back the whole new comment, its body as HTML since
/// writes ask for raw_json, and its parent the thing it answers. Replies saying
/// "bare" or "legacy" get only an ID, or the entity-escaped body listings carry.
fn new_reply(text: &str, parent: &str) -> Value {
    if text == "bare" {
        return json!({ "data": { "id": "newreply" } });
    }
    let html = paragraph(text);
    thing(
        "t1",
        json!({
            "id": "newreply", "name": "t1_newreply", "parent_id": parent, "link_id": "t3_post1", "author": "owner",
            "body": text, "body_html": if text == "legacy" { escape(&html) } else { html },
            "permalink": "/r/test/comments/post1/discussion/newreply/", "created": now(), "created_utc": now(), "ups": 1,
            "score": 1, "likes": true, "edited": false, "replies": "", "score_hidden": false, "archived": false,
            "locked": false,
        }),
    )
}

#[derive(Default)]
struct Reddit {
    /// Text saved by /api/editusertext, by fullname, which /api/info then lists.
    edited: HashMap<String, String>,
    listed_reply: Option<Value>,
    is_reply_blocked: bool,
    has_throttled: bool,
}

pub fn reddit() -> impl Fn(&Sent) -> Reply + Send + Sync + 'static {
    let reddit = Mutex::new(Reddit::default());
    move |sent| reddit.lock().unwrap().answer(sent)
}

impl Reddit {
    fn edited_thing(&self, name: &str) -> Option<Value> {
        let thing = own_thing(name)?;
        let Some(text) = self.edited.get(name) else { return Some(thing) };
        let html = escape(&paragraph(text));
        Some(if thing["kind"] == "t1" {
            with(&thing, json!({ "body": escape(text), "body_html": html }))
        } else {
            with(&thing, json!({ "selftext": escape(text), "selftext_html": (!text.is_empty()).then_some(html) }))
        })
    }

    /// Old reddit sends the new comment's fullname and its own markup instead
    /// (as seen 2026-12-02), then lists the comment in /api/info.api, its body
    /// entity-escaped. A reply saying "unlisted" isn't listed yet, and reading
    /// one saying "blocked" gets Reddit's block page.
    fn old_reddit_reply(&mut self, text: &str, parent: &str) -> Value {
        let reply = new_reply(text, parent);
        self.is_reply_blocked = text == "blocked";
        let body = escape(reply["data"]["body_html"].as_str().unwrap_or_default());
        self.listed_reply =
            (!["unlisted", "blocked"].contains(&text)).then(|| with(&reply, json!({ "body_html": body })));
        let markup =
            format!(r#"<div class="thing id-t1_newreply comment"><div class="md"><p>{}</p></div></div>"#, escape(text));
        thing(
            "t1",
            json!({
                "id": "t1_newreply", "parent": parent, "link": "t3_post1", "replies": "", "content": markup,
                "contentHTML": markup, "contentText": text,
            }),
        )
    }

    fn write(&mut self, sent: &Sent) -> Reply {
        match sent.header("authorization").unwrap_or_default() {
            "Bearer expired" => return Reply::new(401, ""),
            // Rate limited on its first write only, or on every one.
            "Bearer throttled" if !self.has_throttled => {
                self.has_throttled = true;
                return Reply::new(429, "Too Many Requests");
            }
            "Bearer throttled-always" => return Reply::new(429, "Too Many Requests"),
            "Bearer redirect" => return Reply::redirect(307, "https://www.reddit.com/login"),
            "Bearer limited" => {
                return Reply::json(json!({ "json": { "errors": [["RATELIMIT", "Try later", ""]] } }));
            }
            "Bearer unavailable" => return Reply::new(503, "Unavailable"),
            "Bearer suspended" => return Reply::new(403, "Forbidden"),
            "Bearer unexpected" => return Reply::json(json!({ "message": "unexpected" })),
            _ => {}
        }
        let has_cookie = sent.header("cookie").is_some();
        let form = form(sent);
        let field = |name: &str| form.get(name).cloned().unwrap_or_default();
        let (name, text) = (field("thing_id"), field("text"));
        let data = match sent.url.path() {
            "/api/submit" => json!({ "id": "newpost" }),
            "/api/comment" if has_cookie => json!({ "things": [self.old_reddit_reply(&text, &name)] }),
            "/api/comment" => json!({ "things": [new_reply(&text, &name)] }),
            // oauth.reddit.com sends the edited thing back whole; old reddit
            // its fullname and markup, as for a new comment.
            "/api/editusertext" => {
                self.edited.insert(name.clone(), text.clone());
                let thing = own_thing(&name).unwrap();
                let html = (!text.is_empty()).then(|| paragraph(&text));
                json!({ "things": [if has_cookie {
                    let markup = format!(r#"<div class="md"><p>{}</p></div>"#, escape(&text));
                    let data = json!({ "id": name, "content": markup, "contentHTML": markup, "contentText": text });
                    json!({ "kind": thing["kind"], "data": data })
                } else if thing["kind"] == "t1" {
                    with(&thing, json!({ "body": text, "body_html": html }))
                } else {
                    with(&thing, json!({ "selftext": text, "selftext_html": html }))
                }] })
            }
            _ => return Reply::json(json!({})),
        };
        Reply::json(json!({ "json": { "errors": [], "data": data } }))
    }

    fn answer(&mut self, sent: &Sent) -> Reply {
        let path = sent.url.path();
        let cookie = sent.header("cookie");
        let token = sent.header("authorization");
        let account = json!({ "name": "reader", "link_karma": 30, "comment_karma": 2688 });
        match path {
            // OAuth apps get a token named after them; those ending in
            // "-refused" don't.
            "/api/v1/access_token" => {
                let app = base64::engine::general_purpose::STANDARD.decode(&token.unwrap()["Basic ".len()..]).unwrap();
                let app = String::from_utf8(app).unwrap();
                let app = app.trim_end_matches(':');
                return if app.ends_with("-refused") {
                    Reply::json(json!({ "message": "Unauthorized", "error": 401 })).status(401)
                } else {
                    let token = format!("token-for-{app}");
                    Reply::json(
                        json!({ "access_token": token, "token_type": "bearer", "expires_in": 86400, "scope": "*" }),
                    )
                };
            }
            "/api/me.json" if cookie == Some("reddit_session=expired") => {
                return Reply::json(json!({ "data": { "modhash": "" } }));
            }
            "/api/me.json" => {
                return Reply::json(json!({ "data": merge(account, json!({ "modhash": "fixture-modhash" })) }));
            }
            "/api/v1/me" if token == Some("Bearer expired") => return Reply::new(401, ""),
            "/api/v1/me" => return Reply::json(account),
            "/api/submit" | "/api/vote" | "/api/comment" | "/api/del" | "/api/editusertext" => return self.write(sent),
            _ => {}
        }

        // Cookie feeds and searches read old reddit's page, then load its posts
        // from /api/info.api. oauth.reddit.com serves JSON without an extension.
        let is_json = sent.host() == "oauth.reddit.com" || path.ends_with(".json") || path.ends_with(".api");
        let page = |things: &[Value], next: &str| {
            let names = things.iter().map(|thing| thing["data"]["name"].as_str().unwrap());
            let rows: String =
                names.map(|name| format!(r#"<div class="thing" data-fullname="{name}"></div>"#)).collect();
            Reply::html(format!(r#"<div id="siteTable">{rows}</div>{next}"#))
        };
        let listing = |things: &[Value]| match is_json {
            true => Reply::json(json!({ "data": { "children": things, "after": null } })),
            false => page(things, ""),
        };
        if path == "/api/info" || path == "/api/info.api" {
            let id = sent.param("id");
            if id == "t1_newreply" {
                return if self.is_reply_blocked {
                    Reply::html("<body>Blocked</body>").status(403)
                } else {
                    listing(self.listed_reply.as_slice())
                };
            }
            if let Some(things) = id.split(',').map(|name| self.edited_thing(name)).collect::<Option<Vec<Value>>>() {
                return listing(&things);
            }
        }
        // The account's posts, newest first, in two pages, and its comments.
        // Old reddit's page links the next one; JSON gives its cursor.
        if let Some(kind) = path.strip_prefix("/user/reader/") {
            // More posts than a job tries when every write is refused.
            if token == Some("Bearer suspended") {
                let many = (1..=6).map(|n| json!({ "id": format!("many{n}"), "name": format!("t3_many{n}") }));
                let own = own_thing("t3_mine1").unwrap();
                return listing(&many.map(|name| with(&own, name)).collect::<Vec<_>>());
            }
            if token == Some("Bearer newcomer") {
                return listing(&[]);
            }
            let (names, after) = if kind.starts_with("comments") {
                (vec!["t1_c1"], None)
            } else if sent.param("after") == "t3_link1" {
                (vec!["t3_old1"], None)
            } else {
                (vec!["t3_mine1", "t3_link1"], Some("t3_link1"))
            };
            let things: Vec<Value> = names.iter().map(|name| self.edited_thing(name).unwrap()).collect();
            if sent.host() == "oauth.reddit.com" {
                return Reply::json(json!({ "data": { "children": things, "after": after } }));
            }
            let next = after.map(|after| {
                format!(
                    r#"<a href="https://old.reddit.com{path}?count=2&amp;after={after}" rel="nofollow next">next</a>"#
                )
            });
            return page(&things, &next.unwrap_or_default());
        }

        if path.starts_with("/r/broken/") {
            return Reply::new(503, "Unavailable");
        }
        if path.starts_with("/r/empty/") {
            return listing(&[]);
        }
        // Communities Reddit blocks for cookies only, or for tokens only.
        if (path.starts_with("/r/cookieblocked/") && cookie.is_some())
            || (path.starts_with("/r/oauthblocked/") && token.is_some())
            || (cookie.is_none() && token.is_none())
            || !sent.param("after").is_empty()
        {
            return Reply::new(403, "Blocked");
        }
        if path.starts_with("/subreddits/search") {
            return listing(&[]);
        }
        if path.trim_end_matches(".json").ends_with("/about") {
            return Reply::json(json!({ "data": { "display_name": "test", "subscribers": 42 } }));
        }
        if let Some(id) = path.strip_prefix("/comments/") {
            let shut = |kind: &str| {
                let id = format!("{kind}1");
                with(&post(), json!({ "id": id, "name": format!("t3_{id}"), kind: true }))
            };
            let post = match id {
                // Discussions that take no new comments.
                id if id.starts_with("locked1") => shut("locked"),
                id if id.starts_with("archived1") => shut("archived"),
                id if id.starts_with("mine1") => self.edited_thing("t3_mine1").unwrap(),
                _ => post(),
            };
            return Reply::json(json!([{ "data": { "children": [post] } }, { "data": { "children": [comment()] } }]));
        }
        listing(&[post()])
    }
}
