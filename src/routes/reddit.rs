//! Posting, voting, editing and deleting on Reddit, with the reader's own
//! credential.
use super::refuse;
use super::threads::comment_depth;
use crate::auth::{Session, authenticate};
use crate::js::{Json, length, now_seconds, show};
use crate::params::Params;
use crate::reddit_auth::{Credential, instance_read_only};
use crate::reddit_cleanup::{Action, is_usable_text};
use crate::utils::reddit_html::decode;
use crate::utils::{is_base36, is_community_name, is_fullname};
use crate::views::{Comments, Compose, Edit, StartCleanup, ViewQuery};
use crate::web::{Halt, Outcome, Reply, Request, decode_path};
use serde_json::{Value, json};
use url::Url;

const MAX_COMMENT: usize = 10000;
const MAX_POST: usize = 40000;
const MAX_TITLE: usize = 300;

/// A signed-in reader who may write.
struct Writer<'r> {
    session: Session<'r>,
    credential: Credential,
}

/// The post, or the comment on it, that a path names.
struct Target {
    post_id: String,
    comment_id: Option<String>,
}

impl Target {
    /// Its fullname.
    fn name(&self) -> String {
        match &self.comment_id {
            Some(id) => format!("t1_{id}"),
            None => format!("t3_{}", self.post_id),
        }
    }

    /// Its address here.
    fn path(&self) -> String {
        match &self.comment_id {
            Some(id) => format!("/comments/{}/comment/{id}", self.post_id),
            None => format!("/comments/{}", self.post_id),
        }
    }

    fn read(parts: &[&str]) -> Result<Target, Halt> {
        let id = |part: &&str| {
            let id = decode_path(part)?;
            if is_base36(&id) && id.len() <= 20 { Ok(id) } else { Err(refuse(400, "Invalid Reddit ID.")) }
        };
        Ok(Target { post_id: id(&parts[0])?, comment_id: parts.get(1).map(id).transpose()? })
    }
}

/// `route` is the path below /reddit in lower case, and `parts` as sent.
pub async fn answer(request: &Request, route: &[&str], parts: &[&str]) -> Outcome {
    let session = authenticate(request).await?;
    // Refusals aren't stored either: another setting can lift them.
    respond(request, session, route, parts).await.map(Reply::not_stored).map_err(|halt| halt.map(Reply::not_stored))
}

async fn respond(request: &Request, session: Session<'_>, route: &[&str], parts: &[&str]) -> Outcome {
    let Some(credential) = session.credential.clone() else {
        return Err(refuse(
            403,
            if instance_read_only() {
                "This instance is read-only."
            } else {
                "To write on Reddit, save your own session cookie or bearer token and uncheck Read-only in Preferences."
            },
        ));
    };
    let writer = Writer { session, credential };
    let is_post = request.method == "POST";
    let target = || Target::read(&parts[1..]);
    match (is_post, route) {
        (false, ["submit"]) => {
            writer.composer(Compose { community: request.param("sr").unwrap_or(""), ..Compose::default() }).await
        }
        (true, ["submit"]) => writer.submit().await,
        (false, ["reply", _] | ["reply", _, _]) => writer.reply_page(&target()?, "", None).await,
        (true, ["reply", _] | ["reply", _, _]) => writer.reply(&target()?).await,
        (false, ["edit", _] | ["edit", _, _]) => writer.edit_page(&target()?).await,
        (true, ["edit", _] | ["edit", _, _]) => writer.edit(&target()?).await,
        (false, ["delete", _] | ["delete", _, _]) => writer.editor(&target()?, true, "", None).await,
        (true, ["delete", _] | ["delete", _, _]) => writer.delete(&target()?).await,
        (true, ["cleanup"]) => writer.cleanup().await,
        (true, ["cleanup", "stop"]) => {
            request.app.cleanups.stop(writer.session.user.id);
            Ok(Reply::see_other("/dashboard?message=cleanup-stopping#reddit-cleanup"))
        }
        // The dashboard follows a running job's progress here.
        (false, ["cleanup", "status"]) => {
            let status = request.app.cleanups.status(writer.session.user.id);
            Ok(Reply::json(&status.map_or(Value::Null, |status| status.json)))
        }
        (true, ["vote"]) => writer.vote().await,
        _ => Ok(Reply::not_found(request.method.as_str(), request.path())),
    }
}

fn json_error(status: u16, error: &str) -> Outcome {
    Ok(Reply::json(&json!({ "error": error })).with_status(status))
}

/// A field as readers see it. Listings escape their text once; answers to
/// writes, which ask for raw JSON, come as written, and `raw` says so.
fn source(value: &Value, raw: bool) -> Option<String> {
    value.as_str().map(|text| if raw { text.to_string() } else { decode(text) })
}

/// HTML from either kind of answer.
fn rendered(value: &Value) -> Option<String> {
    value.as_str().map(|html| if html.starts_with("&lt;") { decode(html) } else { html.to_string() })
}

/// A comment just written, ready to show in its thread.
fn new_comment(thing: Option<&Value>, raw: bool) -> Option<Value> {
    let thing = thing.filter(|thing| thing.at("kind") == "t1")?;
    let mut data = thing.at("data").clone();
    data["body_html"] = json!(rendered(data.at("body_html"))?);
    if let Some(body) = source(data.at("body"), raw) {
        data["body"] = json!(body);
    }
    if !data.at("created").is_number() {
        data["created"] = json!(now_seconds());
    }
    data["replies"] = json!("");
    Some(json!({ "kind": "t1", "data": data }))
}

/// A comment's or text post's text: what its writer typed, and its HTML.
#[derive(Default)]
struct Text {
    source: Option<String>,
    html: Option<String>,
}

/// None when the thing isn't the kind asked for, or isn't text.
fn text_of(thing: Option<&Value>, target: &Target, raw: bool) -> Option<Text> {
    let is_comment = target.comment_id.is_some();
    let thing = thing.filter(|thing| thing.at("kind") == if is_comment { "t1" } else { "t3" })?;
    let data = thing.at("data");
    if !data.is_object() || (!is_comment && data.at("is_self") != true) {
        return None;
    }
    let written = if data.at("body").is_string() { data.at("body") } else { data.at("selftext") };
    let html = rendered(data.at(if is_comment { "body_html" } else { "selftext_html" }));
    // A post edited to no text has no HTML.
    let is_emptied = !is_comment && written == "";
    Some(Text { source: source(written, raw), html: html.or(is_emptied.then(String::new)) })
}

impl Writer<'_> {
    fn request(&self) -> &Request {
        self.session.request
    }

    async fn composer(&self, form: Compose<'_>) -> Outcome {
        Ok(Reply::page(form.page(&self.session.page(ViewQuery::default()).await?)))
    }

    async fn submit(&self) -> Outcome {
        let request = self.request();
        let community = request.field("sr").trim();
        let community = match community.get(..2) {
            Some(prefix) if prefix.eq_ignore_ascii_case("r/") => &community[2..],
            _ => community,
        };
        let (title, url) = (request.field("title").trim(), request.field("url").trim());
        let (kind, text) = (request.field("kind"), request.field("text"));
        let form = Compose { community, title, is_link: kind == "link", url, text, ..Compose::default() };
        let is_feed = matches!(community.to_lowercase().as_str(), "all" | "popular");
        let error = if !is_community_name(community) || is_feed {
            Some("Enter a single community name.")
        } else if title.is_empty() || length(title) > MAX_TITLE {
            Some("Enter a title of up to 300 characters.")
        } else if form.is_link {
            let is_web = Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"));
            (!is_web).then_some("Enter an HTTP or HTTPS link.")
        } else {
            let is_text = kind == "self" && length(text) <= MAX_POST;
            (!is_text).then_some("Choose a text or link post. Text can be up to 40,000 characters.")
        };
        if error.is_some() {
            return Ok(self.composer(Compose { error, ..form }).await?.with_status(400));
        }
        let content = if form.is_link { ("url", url) } else { ("text", text) };
        let fields = Params::from([("sr", community), ("title", title), ("kind", kind), content]);
        match request.app.reddit.write("submit", &fields, &self.credential).await {
            Ok(written) => Ok(Reply::see_other(&format!("/comments/{}", written.id))),
            Err(error) => {
                let form = Compose { error: Some(&error.message), ..form };
                Ok(self.composer(form).await?.with_status(error.status))
            }
        }
    }

    async fn reply_page(&self, target: &Target, text: &str, error: Option<&str>) -> Outcome {
        let (post_id, comment_id) = (Some(target.post_id.as_str()), target.comment_id.as_deref());
        self.composer(Compose { post_id, comment_id, text, error, ..Compose::default() }).await
    }

    /// A reply to a comment, or a comment on the post itself. The form a
    /// comment opens under itself, and the one at the top of a post's comments,
    /// ask for JSON and show the new comment in place. Without scripts, the
    /// same forms post here and go on to the new comment's thread.
    async fn reply(&self, target: &Target) -> Outcome {
        let request = self.request();
        let reddit = &request.app.reddit;
        let inline = request.wants_json();
        let text = request.field("text");
        let is_reply = target.comment_id.is_some();
        if text.trim().is_empty() || length(text) > MAX_COMMENT {
            let thing = if is_reply { "reply" } else { "comment" };
            return self
                .reply_failed(target, inline, 400, &format!("Enter a {thing} of up to 10,000 characters."))
                .await;
        }
        let fields = Params::new().with("thing_id", target.name()).with("text", text);
        let written = match reddit.write("comment", &fields, &self.credential).await {
            Ok(written) => written,
            Err(error) => return self.reply_failed(target, inline, error.status, &error.message).await,
        };
        let location = format!("/comments/{}/comment/{}", target.post_id, written.id);
        if !inline {
            return Ok(Reply::see_other(&location));
        }
        let comment = match new_comment(written.thing.as_ref(), true) {
            Some(comment) => Some(comment),
            None => new_comment(reddit.written_comment(&written.id, &self.credential).await.as_ref(), false),
        };
        let Some(comment) = comment else { return Ok(Reply::json(&json!({ "location": location }))) };
        let page = self.session.fragment(ViewQuery::default())?;
        // Its author is the account that wrote it: the reader's.
        let author = show(comment.at("data").at("author"));
        let view = Comments {
            page: &page,
            post_id: &target.post_id,
            sort: "confidence",
            account: Some(&author),
            locked: false,
        };
        // A comment on the post leads the discussion; a reply nests at least
        // one level down.
        let depth = if is_reply { comment_depth(request, 1) } else { 0 };
        Ok(Reply::json(&json!({ "html": view.list(&[comment], depth).into_string() })))
    }

    async fn reply_failed(&self, target: &Target, inline: bool, status: u16, error: &str) -> Outcome {
        if inline {
            return json_error(status, error);
        }
        Ok(self.reply_page(target, self.request().field("text"), Some(error)).await?.with_status(status))
    }

    async fn editor(&self, target: &Target, deleting: bool, text: &str, error: Option<&str>) -> Outcome {
        let view = Edit { post_id: &target.post_id, comment_id: target.comment_id.as_deref(), deleting, error, text };
        Ok(Reply::page(view.page(&self.session.page(ViewQuery::default()).await?)))
    }

    /// Without scripts, edit opens this page with the text as Reddit has it.
    /// Reddit refuses to change anyone else's, so reddont sends what it's asked
    /// and reports Reddit's answer.
    async fn edit_page(&self, target: &Target) -> Outcome {
        let thing = self.request().app.reddit.written_thing(&target.name(), &self.credential).await;
        let source = text_of(thing.as_ref(), target, false).and_then(|text| text.source);
        let (status, error) = match (&thing, &source) {
            (None, _) => (502, Some("Reddit did not return this. Try again later.")),
            (Some(_), None) => (400, Some("Only comments and text posts can be edited.")),
            (Some(_), Some(_)) => (200, None),
        };
        Ok(self.editor(target, false, source.as_deref().unwrap_or(""), error).await?.with_status(status))
    }

    /// The form edit opens in place asks for JSON and gets the new text's HTML
    /// back to show there. Without scripts, the page posts here too and goes on
    /// to the thread.
    async fn edit(&self, target: &Target) -> Outcome {
        let request = self.request();
        let reddit = &request.app.reddit;
        let inline = request.wants_json();
        let text = request.field("text");
        let is_comment = target.comment_id.is_some();
        let problem = if is_comment {
            (text.trim().is_empty() || length(text) > MAX_COMMENT)
                .then_some("Enter a comment of up to 10,000 characters.")
        } else {
            (length(text) > MAX_POST).then_some("Text can be up to 40,000 characters.")
        };
        if let Some(problem) = problem {
            return self.edit_failed(target, false, inline, 400, problem).await;
        }
        let name = target.name();
        let fields = Params::from([("thing_id", name.as_str()), ("text", text)]);
        let written = match reddit.write("editusertext", &fields, &self.credential).await {
            Ok(written) => written,
            Err(error) => return self.edit_failed(target, false, inline, error.status, &error.message).await,
        };
        if !inline {
            return Ok(Reply::see_other(&target.path()));
        }
        let html = match text_of(written.thing.as_ref(), target, true).and_then(|text| text.html) {
            Some(html) => Some(html),
            None => {
                let thing = reddit.written_thing(&name, &self.credential).await;
                text_of(thing.as_ref(), target, false).and_then(|text| text.html)
            }
        };
        let Some(html) = html else { return Ok(Reply::json(&json!({ "location": target.path() }))) };
        let html = request.page().edited_text(&html);
        Ok(Reply::json(&json!({ "html": html, "text": text })))
    }

    async fn edit_failed(&self, target: &Target, deleting: bool, inline: bool, status: u16, error: &str) -> Outcome {
        if inline {
            return json_error(status, error);
        }
        let text = self.request().field("text");
        Ok(self.editor(target, deleting, text, Some(error)).await?.with_status(status))
    }

    /// Delete asks first: in the page, a prompt; without scripts, a page.
    async fn delete(&self, target: &Target) -> Outcome {
        let request = self.request();
        let inline = request.wants_json();
        let fields = Params::new().with("id", target.name());
        if let Err(error) = request.app.reddit.write("del", &fields, &self.credential).await {
            return self.edit_failed(target, true, inline, error.status, &error.message).await;
        }
        // The thread shows the post or comment as Reddit now has it, deleted.
        Ok(if inline { Reply::json(&json!({ "deleted": true })) } else { Reply::see_other(&target.path()) })
    }

    /// Delete all and Edit all, from the dashboard. It asks for confirmation
    /// with a prompt and sends confirmed=1; without scripts the request comes
    /// here unconfirmed, and this page asks.
    async fn cleanup(&self) -> Outcome {
        let request = self.request();
        let text = request.field("text");
        let include_comments = request.is_checked("includeComments");
        let action = match request.field("action") {
            "delete" => Action::Delete,
            "edit" if is_usable_text(text) => Action::Edit(text.to_string()),
            "edit" => return Ok(Reply::see_other("/dashboard?message=cleanup-text-invalid#reddit-cleanup")),
            _ => return Err(refuse(400, "Choose delete or edit.")),
        };
        if !request.is_checked("confirmed") {
            let account = self.session.account_name().await;
            let text = (action != Action::Delete).then_some(text);
            let view = StartCleanup { text, include_comments, account: account.as_deref() };
            return Ok(Reply::page(view.page(&self.session.page(ViewQuery::default()).await?)));
        }
        let started = request.app.cleanups.start(self.session.user.id, &self.credential, action, include_comments);
        let message = if started { "cleanup-started" } else { "cleanup-running" };
        Ok(Reply::see_other(&format!("/dashboard?message={message}#reddit-cleanup")))
    }

    async fn vote(&self) -> Outcome {
        let request = self.request();
        let (id, direction) = (request.field("id"), request.field("dir"));
        if !is_fullname(id, &["t1", "t3"]) || id.len() > 23 || !matches!(direction, "1" | "-1" | "0") {
            return Err(refuse(400, "Invalid vote."));
        }
        let fields = Params::from([("id", id), ("dir", direction)]);
        match request.app.reddit.write("vote", &fields, &self.credential).await {
            Ok(_) => Ok(Reply::empty()),
            Err(error) => Err(refuse(error.status, &error.message)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_comment_needs_only_its_text() {
        let sent = json!({ "kind": "t1", "data": { "id": "c9", "body_html": "&lt;p&gt;Hi&lt;/p&gt;" } });
        let comment = new_comment(Some(&sent), true).unwrap();
        assert_eq!(comment["data"]["body_html"], "<p>Hi</p>");
        assert!(comment["data"].get("body").is_none());
        assert!(comment["data"]["created"].as_i64().unwrap() >= now_seconds() - 1);
        for unusable in [json!({ "kind": "t3" }), json!({ "kind": "t1", "data": { "id": "c9" } })] {
            assert!(new_comment(Some(&unusable), true).is_none());
        }
    }
}
