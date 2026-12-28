//! Replying, editing and deleting without leaving the page.
use crate::support::map;
use crate::tab::{Sent, Tab};
use crate::web::Reply;
use serde_json::{Value, json};

/// A comment as src/views/comment.rs renders it, with each layout's links.
struct Comment<'a> {
    id: &'a str,
    author: &'a str,
    body: &'a str,
    /// The text as written, which only the reader's own comments have.
    source: Option<&'a str>,
    replies: String,
}

const COMMENT: Comment =
    Comment { id: "c1", author: "alice", body: "<p>Hello</p>", source: None, replies: String::new() };

impl Comment<'_> {
    fn html(&self) -> String {
        let Comment { id, author, body, .. } = self;
        let name = if author.is_empty() {
            String::new()
        } else {
            format!(r#"<a class="author" href="https://www.reddit.com/user/{author}">{author}</a>"#)
        };
        let own = |html: String| if self.source.is_some() { html } else { String::new() };
        let source = own(format!(r#"<template class="edit-source">{}</template>"#, self.source.unwrap_or_default()));
        let links = own(format!(
            r#"<li class="own-action"><a href="/reddit/edit/abc/{id}" data-inline-edit>edit</a></li>
            <li class="own-action"><a href="/reddit/delete/abc/{id}" data-inline-delete>delete</a></li>"#
        ));
        let menu = own(format!(
            r#"<a class="m-menu-item own-action" href="/reddit/edit/abc/{id}" data-inline-edit><span>Edit</span></a>
            <a class="m-menu-item own-action" href="/reddit/delete/abc/{id}" data-inline-delete><span>Delete</span></a>"#
        ));
        let replies = match self.replies.as_str() {
            "" => String::new(),
            replies => format!(r#"<div class="replies">{replies}</div>"#),
        };
        format!(
            r#"<div class="comment"><details id="{id}" open=""><summary class="expand-comments">
                <div class="comment-info-container"><p class="tagline">{name}</p></div>
                <span class="m-comment-head m-only"><span class="m-comment-author">{author}</span></span>
            </summary>
            <div class="comment-content">
                <div class="comment-body">{body}</div>{source}
                <ul class="flat-list buttons d-only"><li><a href="/comments/abc/comment/{id}">permalink</a></li>{links}
                    <li><a href="/reddit/reply/abc/{id}" data-inline-reply>reply</a></li></ul>
                <div class="m-comment-actions m-only">
                    <a class="m-comment-reply" href="/reddit/reply/abc/{id}" data-inline-reply><span>Reply</span></a>
                    <details class="m-overflow"><summary class="m-overflow-btn"></summary><div class="m-menu">{menu}</div></details>
                </div>{replies}
            </div></details></div>"#
        )
    }
}

/// A post's top part as src/views/thread.rs renders it for its author.
fn post(text: Option<&str>, source: &str) -> String {
    let text = text.map_or(String::new(), |text| format!(r#"<div class="self-text">{text}</div>"#));
    format!(
        r#"<div class="hero post-hero">
            <div class="m-post-head m-only"><details class="m-overflow"><summary class="m-overflow-btn"></summary><div class="m-menu">
                <a class="m-menu-item own-action" href="/reddit/edit/abc" data-inline-edit><span>Edit</span></a>
                <a class="m-menu-item own-action" href="/reddit/delete/abc" data-inline-delete><span>Delete</span></a>
            </div></details></div>
            <h2 class="post-title">A post</h2>
            <ul class="flat-list buttons d-only">
                <li class="own-action"><a href="/reddit/edit/abc" data-inline-edit>edit</a></li>
                <li class="own-action"><a href="/reddit/delete/abc" data-inline-delete>delete</a></li>
            </ul>{text}
            <template class="edit-source">{source}</template>
            <div class="m-post-actions m-only"></div>
        </div>"#
    )
}

const POST_COMMENT_FORM: &str = r#"<form class="inline-reply post-comment" action="/reddit/reply/abc" method="post">
    <input type="hidden" name="_csrf" value="csrf-token">
    <textarea name="text" rows="4" maxlength="10000" required aria-label="Comment on this post"></textarea>
    <div class="inline-reply-actions"><button type="submit">Comment</button><span class="inline-reply-status" role="status"></span></div>
</form>"#;

/// A page with both scripts, as a reader who can write gets it.
fn page(html: &str) -> Tab {
    let tab =
        Tab::open(&format!(r#"<meta name="csrf-token" content="csrf-token"><div class="page-content">{html}</div>"#));
    tab.load("public/replies.js");
    tab.load("public/edits.js");
    tab
}

fn answer(tab: &Tab, reply: Reply) {
    tab.answer(reply);
    assert_eq!(tab.count("[data-sending]"), 0);
}

fn plain(status: u16, text: &'static str) -> Reply {
    Reply::new(status, text).header("content-type", "text/plain; charset=utf-8")
}

fn offline() -> Reply {
    Reply::failed("the connection dropped")
}

/// Where the one element a selector finds stands among its parent's children.
fn position(tab: &Tab, selector: &str) -> u64 {
    tab.eval(&format!("one({0}).parentElement.children.indexOf(one({0}))", json!(selector))).as_u64().unwrap()
}

#[track_caller]
fn last_request(tab: &Tab) -> Sent {
    let sent = tab.requests().pop().unwrap();
    assert_eq!((sent.method.as_str(), sent.redirect.as_str()), ("POST", "error"));
    assert_eq!(sent.headers, json!({ "Accept": "application/json", "X-CSRF-Token": "csrf-token" }));
    sent
}

/// Clicks that open a new tab or window, or a menu.
fn other_clicks() -> [Value; 6] {
    [
        json!({ "button": 1 }),
        json!({ "button": 2 }),
        json!({ "ctrlKey": true }),
        json!({ "metaKey": true }),
        json!({ "shiftKey": true }),
        json!({ "altKey": true }),
    ]
}

const CONTENT: &str = "#c1 > .comment-content";
const REPLY: &str = "#c1 > .comment-content > ul a[data-inline-reply]";
const PHONE_REPLY: &str = "#c1 > .comment-content > .m-comment-actions > a[data-inline-reply]";
const REPLY_FORM: &str = "#c1 > .comment-content > form.inline-reply";

#[test]
fn a_reply_link_opens_one_form_under_its_comment_and_cancel_keeps_the_draft() {
    let replies = Comment { id: "c2", ..COMMENT }.html();
    let stray = r#"<a class="stray" href="/reddit/reply/abc/elsewhere" data-inline-reply>reply</a>"#;
    let tab = page(&format!("{stray}{}", Comment { replies, ..COMMENT }.html()));
    for details in other_clicks() {
        assert!(!tab.dispatch("click", REPLY, details));
    }
    assert!(!tab.click(".stray") && !tab.click(CONTENT));
    assert_eq!(tab.count("form.inline-reply"), 0);

    assert!(tab.click(REPLY));
    assert_eq!(
        (tab.get(REPLY_FORM, "action"), tab.get(REPLY_FORM, "method")),
        (json!("/reddit/reply/abc/c1"), json!("post"))
    );
    let buttons = format!("{REPLY_FORM} button");
    assert_eq!(tab.all(&buttons, "textContent"), ["Reply", "Cancel"]);
    assert_eq!(tab.all(&buttons, "type"), ["submit", "button"]);
    assert_eq!(position(&tab, REPLY_FORM) + 1, position(&tab, &format!("{CONTENT} > .replies")));
    let (text, cancel) = (format!("{REPLY_FORM} textarea"), format!("{REPLY_FORM} button[data-cancel]"));
    assert_eq!(tab.attribute(&text, "aria-label").as_deref(), Some("Reply to alice"));
    let limits = ["name", "rows", "maxLength", "required"].map(|property| tab.get(&text, property));
    assert_eq!(limits, [json!("text"), json!(4), json!(10000), json!(true)]);
    assert!(tab.is_focused(&text));

    tab.set(&text, "value", "A draft");
    tab.click(&cancel);
    assert_eq!(tab.get(REPLY_FORM, "hidden"), true);
    assert!(tab.is_focused(REPLY));

    // The phone layout's link opens the same form, draft and all.
    tab.click(&format!("{PHONE_REPLY} span"));
    assert_eq!(tab.count("form.inline-reply"), 1);
    assert_eq!((tab.get(REPLY_FORM, "hidden"), tab.get(&text, "value")), (json!(false), json!("A draft")));
    tab.click(&cancel);
    assert!(tab.is_focused(PHONE_REPLY));
}

#[test]
fn a_comment_without_its_authors_name_still_gets_a_labelled_form() {
    let tab = page(&Comment { author: "", ..COMMENT }.html());
    tab.click(REPLY);
    assert_eq!(tab.attribute("form.inline-reply textarea", "aria-label").as_deref(), Some("Reply"));
}

#[test]
fn a_posted_reply_joins_the_top_of_its_comments_replies() {
    let tab = page(&Comment { replies: Comment { id: "c2", ..COMMENT }.html(), ..COMMENT }.html());
    tab.click(REPLY);
    tab.set(&format!("{REPLY_FORM} textarea"), "value", "Nice");
    assert!(tab.submit(REPLY_FORM));
    assert_eq!(tab.attribute(REPLY_FORM, "aria-busy").as_deref(), Some("true"));
    assert_eq!(tab.get(&format!("{REPLY_FORM} button[type=\"submit\"]"), "disabled"), true);
    assert_eq!(tab.get(&format!("{REPLY_FORM} textarea"), "readOnly"), true);
    assert_eq!(tab.text(&format!("{REPLY_FORM} .inline-reply-status")), "Posting…");
    // A second press while the first is on its way.
    tab.submit(REPLY_FORM);
    assert_eq!(tab.requests().len(), 1);
    let sent = last_request(&tab);
    assert_eq!(sent.url, "/reddit/reply/abc/c1");
    assert_eq!(sent.fields(), map(&[("text", "Nice"), ("depth", "1")]));

    let reply = |id| Comment { id, author: "me", body: "<p>Nice</p>", ..COMMENT }.html();
    answer(&tab, Reply::json(json!({ "html": reply("new1") })));
    assert_eq!(tab.all(&format!("{CONTENT} > .replies > .comment > details"), "id"), ["new1", "c2"]);
    assert_eq!(tab.count("form.inline-reply"), 0);
    assert!(tab.is_focused("#new1 > summary"));

    // A reply to a comment without replies starts its list, a level deeper.
    tab.click("#c2 > .comment-content > ul a[data-inline-reply]");
    tab.set("#c2 textarea", "value", "Deeper");
    tab.submit("#c2 form.inline-reply");
    assert_eq!(last_request(&tab).fields(), map(&[("text", "Deeper"), ("depth", "2")]));
    answer(&tab, Reply::json(json!({ "html": reply("new2") })));
    assert_eq!(tab.get("#c2", "parentElement.classList.contains('has-replies')"), true);
    assert_eq!(tab.all("#c2 > .comment-content > .replies > .comment > details", "id"), ["new2"]);
    assert!(tab.is_focused("#new2 > summary"));
}

#[test]
fn a_comment_on_the_post_comes_first_and_the_form_stays_for_the_next() {
    let tab = page(&format!(r#"<div class="comments-container">{POST_COMMENT_FORM}{}</div>"#, COMMENT.html()));
    tab.set("form.post-comment textarea", "value", "First!");
    tab.submit("form.post-comment");
    let sent = last_request(&tab);
    assert_eq!(sent.url, "/reddit/reply/abc");
    assert_eq!(sent.fields(), map(&[("text", "First!"), ("depth", "0")]));

    answer(&tab, Reply::json(json!({ "html": Comment { id: "top", author: "me", ..COMMENT }.html() })));
    assert_eq!(position(&tab, "form.post-comment"), 0);
    assert_eq!(tab.all(".comments-container > .comment > details", "id"), ["top", "c1"]);
    assert_eq!(
        (tab.get("form.post-comment textarea", "value"), tab.text(".inline-reply-status")),
        (json!(""), String::new())
    );
    assert_eq!(tab.attribute("form.post-comment", "aria-busy"), None);
    assert!(tab.is_focused("#top > summary"));
}

#[test]
fn a_reply_that_cannot_be_shown_keeps_the_draft_and_says_why() {
    let tab = page(&format!(r#"<div class="comments-container">{POST_COMMENT_FORM}</div>"#));
    tab.set("form.post-comment textarea", "value", "Keep me");
    let unconfirmed = "Reddit did not confirm your reply.";
    let busy = "Reddit says you are doing that too much.";
    for (reply, message) in [
        (offline(), "reddont did not confirm your reply. Check the thread before trying again."),
        (plain(403, "This instance is read-only."), "This instance is read-only."),
        (Reply::json(json!({ "error": busy })), busy),
        (Reply::html("<h1>Bad gateway</h1>").status(502), unconfirmed),
        (Reply::new(500, ""), unconfirmed),
        (Reply::new(200, "{").header("content-type", "application/json"), unconfirmed),
        (Reply::json(json!({ "location": "https://example.com/comments/abc" })), unconfirmed),
    ] {
        tab.submit("form.post-comment");
        answer(&tab, reply);
        assert_eq!(tab.text(".inline-reply-status"), message);
        let text = ["value", "readOnly"].map(|property| tab.get("form.post-comment textarea", property));
        assert_eq!(text, [json!("Keep me"), json!(false)]);
        assert_eq!(tab.get("form.post-comment button", "disabled"), false);
    }
    assert_eq!(tab.recorded("visits"), json!([]));

    // Posted, but reddont can only show it on the new comment's page.
    tab.submit("form.post-comment");
    answer(&tab, Reply::json(json!({ "location": "/comments/abc/comment/new" })));
    assert_eq!(tab.recorded("visits"), json!(["/comments/abc/comment/new"]));
}

#[test]
fn other_forms_submit_as_usual() {
    let tab = page(
        r#"<form class="more" action="/comments/abc/more" method="post"><button type="submit">more</button></form>"#,
    );
    assert!(!tab.submit("form.more"));
    assert!(tab.requests().is_empty());
}

const EDIT: &str = "#c1 > .comment-content > ul a[data-inline-edit]";
const EDIT_FORM: &str = "#c1 > .comment-content > form.inline-edit";
const BODY: &str = "#c1 > .comment-content > .comment-body";
const MENU: &str = "#c1 details.m-overflow";

fn own_comment() -> Comment<'static> {
    Comment { body: "<p>Hello <strong>world</strong></p>", source: Some("Hello **world**"), ..COMMENT }
}

/// Whether the edit form shows, and the text it stands in for.
fn shown(tab: &Tab, form: &str, text: &str) -> (bool, bool) {
    (tab.get(form, "hidden") == false, tab.get(text, "hidden") == false)
}

#[test]
fn edit_opens_a_form_in_place_of_the_text_starting_from_it_as_written() {
    let stray = r#"<a class="stray" href="/reddit/edit/abc/elsewhere" data-inline-edit>edit</a>"#;
    let tab = page(&format!("{stray}{}", own_comment().html()));
    for details in other_clicks() {
        assert!(!tab.dispatch("click", EDIT, details));
    }
    assert!(!tab.click(".stray"));
    assert_eq!(tab.count("form.inline-edit"), 0);

    assert!(tab.click(EDIT));
    assert_eq!(tab.get(EDIT_FORM, "action"), "/reddit/edit/abc/c1");
    assert_eq!(tab.get(EDIT_FORM, "method"), "post");
    let buttons = format!("{EDIT_FORM} button");
    assert_eq!(tab.all(&buttons, "textContent"), ["Save", "Cancel"]);
    assert_eq!(tab.all(&buttons, "type"), ["submit", "button"]);
    assert_eq!(position(&tab, EDIT_FORM), position(&tab, BODY) + 1);
    assert_eq!(shown(&tab, EDIT_FORM, BODY), (true, false));
    let (text, cancel) = (format!("{EDIT_FORM} textarea"), format!("{EDIT_FORM} button[data-cancel]"));
    assert_eq!(tab.get(&text, "value"), "Hello **world**");
    assert_eq!(tab.attribute(&text, "aria-label").as_deref(), Some("Edit comment"));
    let limits = ["name", "rows", "maxLength", "required"].map(|property| tab.get(&text, property));
    assert_eq!(limits, [json!("text"), json!(4), json!(10000), json!(true)]);
    assert!(tab.is_focused(&text));

    tab.set(&text, "value", "A draft");
    tab.click(&cancel);
    assert_eq!(shown(&tab, EDIT_FORM, BODY), (false, true));
    assert!(tab.is_focused(EDIT));

    // The phone layout's menu closes, and the form starts again from the text.
    let phone = format!("{MENU} a[data-inline-edit]");
    tab.set(MENU, "open", true);
    tab.set(&format!("{EDIT_FORM} .inline-reply-status"), "textContent", "An earlier error");
    tab.click(&format!("{phone} span"));
    assert_eq!((tab.get(MENU, "open"), tab.count("form.inline-edit")), (json!(false), 1));
    assert_eq!((shown(&tab, EDIT_FORM, BODY), tab.get(&text, "value")), ((true, false), json!("Hello **world**")));
    assert_eq!(tab.text(&format!("{EDIT_FORM} .inline-reply-status")), "");
    tab.click(&cancel);
    assert!(tab.is_focused(&phone));
}

#[test]
fn a_saved_edit_shows_reddits_new_text_in_place() {
    let tab = page(&own_comment().html());
    tab.click(EDIT);
    let (text, submit) = (format!("{EDIT_FORM} textarea"), format!("{EDIT_FORM} button[type=\"submit\"]"));
    tab.set(&text, "value", "Hello **there**");
    assert!(tab.submit(EDIT_FORM));
    assert_eq!(tab.attribute(EDIT_FORM, "aria-busy").as_deref(), Some("true"));
    assert_eq!((tab.get(&submit, "disabled"), tab.get(&text, "readOnly")), (json!(true), json!(true)));
    assert_eq!(tab.text(&format!("{EDIT_FORM} .inline-reply-status")), "Saving…");
    tab.submit(EDIT_FORM);
    assert_eq!(tab.requests().len(), 1);
    let sent = last_request(&tab);
    assert_eq!((sent.url.as_str(), sent.fields()), ("/reddit/edit/abc/c1", map(&[("text", "Hello **there**")])));

    let saved = json!({ "html": "<p>Hello <strong>there</strong></p>", "text": "Hello **there**" });
    answer(&tab, Reply::json(saved));
    assert_eq!(shown(&tab, EDIT_FORM, BODY), (false, true));
    assert_eq!((tab.attribute(EDIT_FORM, "aria-busy"), tab.get(&submit, "disabled")), (None, json!(false)));
    assert_eq!((tab.text(BODY), tab.text(&format!("{BODY} strong"))), ("Hello there".into(), "there".into()));
    assert!(tab.is_focused(EDIT));

    // The next edit starts from the saved text.
    tab.click(EDIT);
    assert_eq!(tab.get(&text, "value"), "Hello **there**");
}

#[test]
fn an_edit_that_cannot_be_shown_keeps_the_form_open_and_says_why() {
    let tab = page(&own_comment().html());
    tab.click(EDIT);
    let text = format!("{EDIT_FORM} textarea");
    tab.set(&text, "value", "Keep me");
    let unconfirmed = "Reddit did not confirm your edit.";
    for (reply, message) in [
        (offline(), "reddont did not confirm your edit. Check Reddit before trying again."),
        (plain(403, "This instance is read-only."), "This instance is read-only."),
        (Reply::json(json!({ "error": "That comment is archived." })).status(400), "That comment is archived."),
        (Reply::new(500, ""), "Reddit did not confirm the change."),
        (Reply::json(json!({})), unconfirmed),
        (Reply::json(json!({ "location": "//example.com/comments/abc" })), unconfirmed),
    ] {
        tab.submit(EDIT_FORM);
        answer(&tab, reply);
        assert_eq!(tab.text(&format!("{EDIT_FORM} .inline-reply-status")), message);
        assert_eq!(shown(&tab, EDIT_FORM, BODY), (true, false));
        assert_eq!((tab.get(&text, "value"), tab.get(&text, "readOnly")), (json!("Keep me"), json!(false)));
    }
    assert_eq!(tab.recorded("visits"), json!([]));

    // Saved, but reddont can only show it on the comment's page.
    tab.submit(EDIT_FORM);
    answer(&tab, Reply::json(json!({ "location": "/comments/abc/comment/c1" })));
    assert_eq!(tab.recorded("visits"), json!(["/comments/abc/comment/c1"]));
}

const POST_EDIT: &str = ".post-hero > ul a[data-inline-edit]";
const POST_FORM: &str = ".post-hero > form.inline-edit";
const SELF_TEXT: &str = ".post-hero > .self-text";
const POST_MENU: &str = ".post-hero details.m-overflow";

#[test]
fn a_posts_edit_form_takes_the_place_of_its_text() {
    let tab = page(&post(Some("<p>Body</p>"), "Body"));
    tab.click(POST_EDIT);
    assert_eq!(position(&tab, POST_FORM), position(&tab, SELF_TEXT) + 1);
    assert_eq!(shown(&tab, POST_FORM, SELF_TEXT), (true, false));
    let text = format!("{POST_FORM} textarea");
    assert_eq!(tab.attribute(&text, "aria-label").as_deref(), Some("Edit post text"));
    let properties = ["value", "rows", "maxLength", "required"].map(|property| tab.get(&text, property));
    assert_eq!(properties, [json!("Body"), json!(8), json!(40000), json!(false)]);
    tab.set(&text, "value", "New body");
    tab.submit(POST_FORM);
    answer(&tab, Reply::json(json!({ "html": "<p>New body</p>" })));
    assert_eq!((tab.text(SELF_TEXT), shown(&tab, POST_FORM, SELF_TEXT)), ("New body".into(), (false, true)));
}

#[test]
fn a_post_without_text_gets_a_place_for_it_once_it_has_some() {
    let tab = page(&post(None, ""));
    tab.set(POST_MENU, "open", true);
    tab.click(&format!("{POST_MENU} a[data-inline-edit]"));
    assert_eq!(tab.get(POST_MENU, "open"), false);
    assert_eq!(position(&tab, POST_FORM) + 1, position(&tab, ".post-hero > ul.buttons"));
    let text = format!("{POST_FORM} textarea");
    assert_eq!(tab.get(&text, "value"), "");
    let save = |html: &str| {
        tab.submit(POST_FORM);
        answer(&tab, Reply::json(json!({ "html": html })));
    };
    save("");
    assert_eq!(tab.count(SELF_TEXT), 0);

    tab.click(POST_EDIT);
    tab.set(&text, "value", "Some context");
    save("<p>Some context</p>");
    assert_eq!(tab.text(SELF_TEXT), "Some context");
    assert_eq!(position(&tab, SELF_TEXT) + 1, position(&tab, POST_FORM));
    assert_eq!(tab.get(".post-hero > template.edit-source", "content.textContent"), "Some context");
}

#[test]
fn a_post_without_the_text_it_started_from_opens_an_empty_form() {
    let tab = page(
        r#"<div class="hero post-hero"><h2 class="post-title">A post</h2><ul class="flat-list buttons d-only">
        <li class="own-action"><a href="/reddit/edit/abc" data-inline-edit>edit</a></li></ul></div>"#,
    );
    tab.click(POST_EDIT);
    assert_eq!(tab.get(&format!("{POST_FORM} textarea"), "value"), "");
    // Before the buttons.
    assert_eq!(position(&tab, POST_FORM), 1);
}

const DELETE: &str = "#c1 > .comment-content > ul a[data-inline-delete]";

#[test]
fn deleting_a_comment_asks_first_and_then_shows_it_as_reddit_does() {
    let replies = Comment { id: "c2", author: "me", source: Some("My reply"), ..COMMENT }.html();
    let tab = page(&Comment { body: "<p>Mine</p>", source: Some("Mine"), replies, ..COMMENT }.html());
    tab.run("tab.confirms_with = false");
    assert!(tab.click(DELETE));
    let question = "Delete this comment on Reddit? This cannot be undone.";
    assert_eq!(tab.recorded("confirms"), json!([question]));
    assert!(tab.requests().is_empty());

    // An open reply form and edit form go with the comment.
    tab.click(REPLY);
    tab.click(EDIT);
    assert_eq!(tab.get(BODY, "hidden"), true);
    tab.run("tab.confirms_with = true");
    tab.click(DELETE);
    // A second press while the first is on its way.
    tab.click(DELETE);
    assert_eq!(tab.recorded("confirms"), json!([question, question]));
    assert_eq!(tab.requests().len(), 1);
    let sent = last_request(&tab);
    assert_eq!((sent.url.as_str(), sent.body), ("/reddit/delete/abc/c1", None));

    answer(&tab, Reply::new(204, ""));
    assert_eq!((tab.text(BODY), tab.get(BODY, "hidden")), ("[deleted]".into(), json!(false)));
    for gone in [
        "> template",
        "> form",
        "> ul .own-action",
        "> ul [data-inline-reply]",
        "> .m-comment-actions .own-action",
        "> .m-comment-actions [data-inline-reply]",
    ] {
        assert_eq!(tab.count(&format!("{CONTENT} {gone}")), 0, "{gone}");
    }
    assert_eq!(tab.all(&format!("{CONTENT} > ul > li"), "textContent"), ["permalink"]);
    assert_eq!(tab.get("#c1 > summary .author", "localName"), "em");
    assert_eq!(tab.text("#c1 > summary .author"), "[deleted]");
    assert_eq!(tab.text("#c1 > summary .m-comment-author"), "[deleted]");
    assert_eq!(tab.recorded("alerts"), json!([]));

    // Replies to it keep their own links.
    assert_eq!(tab.count("#c2 .own-action"), 4);
    assert_eq!(tab.count("#c2 a[data-inline-reply]"), 2);
    assert_eq!(tab.get("#c2 template.edit-source", "content.textContent"), "My reply");
    assert_eq!(tab.text("#c2 > summary .author"), "me");
}

#[test]
fn a_deleted_comment_with_no_name_to_replace_keeps_its_tagline() {
    let tab = page(&Comment { author: "", source: Some("Mine"), ..COMMENT }.html());
    tab.click(DELETE);
    answer(&tab, Reply::new(204, ""));
    assert_eq!(tab.text(BODY), "[deleted]");
    assert_eq!(tab.count("#c1 > summary .author"), 0);
    assert_eq!(tab.text("#c1 > summary .m-comment-author"), "[deleted]");
}

#[test]
fn deleting_a_post_reloads_it_and_a_failed_delete_says_why() {
    let tab = page(&post(Some("<p>Body</p>"), "Body"));
    tab.set(POST_MENU, "open", true);
    tab.click(&format!("{POST_MENU} a[data-inline-delete]"));
    assert_eq!(tab.get(POST_MENU, "open"), false);
    assert_eq!(tab.recorded("confirms"), json!(["Delete this post on Reddit? This cannot be undone."]));
    assert_eq!(last_request(&tab).url, "/reddit/delete/abc");
    answer(&tab, offline());
    let delete = ".post-hero > ul a[data-inline-delete]";
    tab.click(delete);
    answer(&tab, plain(403, "This instance is read-only."));
    let unconfirmed = "reddont did not confirm the delete. Check Reddit before trying again.";
    assert_eq!(tab.recorded("alerts"), json!([unconfirmed, "This instance is read-only."]));
    assert_eq!(tab.recorded("reloads"), 0);

    tab.click(delete);
    answer(&tab, Reply::json(json!({ "ok": true })));
    assert_eq!(tab.recorded("reloads"), 1);
    assert_eq!(tab.text(SELF_TEXT), "Body");
}

#[test]
fn links_outside_a_comment_or_post_and_other_clicks_are_left_alone() {
    let tab =
        page(r#"<a href="/reddit/delete/abc/x" data-inline-delete>delete</a><button type="button">other</button>"#);
    assert!(!tab.click("a[data-inline-delete]") && !tab.click("button"));
    assert_eq!(tab.recorded("confirms"), json!([]));
}
