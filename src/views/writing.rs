//! The forms that post to Reddit. They serve readers without scripts;
//! replies.js, edits.js and cleanup.js do the same in place.
use super::Page;
use super::layout::{Here, script};
use maud::{Html, html};

const COMMENT_LENGTH: &str = "10000";
const POST_LENGTH: &str = "40000";

/// A new post; with `post_id`, a comment on that post; with `comment_id` as
/// well, a reply to that comment.
#[derive(Default)]
pub struct Compose<'a> {
    pub post_id: Option<&'a str>,
    pub comment_id: Option<&'a str>,
    pub error: Option<&'a str>,
    /// What the reader had filled in.
    pub community: &'a str,
    pub title: &'a str,
    pub is_link: bool,
    pub url: &'a str,
    pub text: &'a str,
}

fn alert(error: Option<&str>) -> Html {
    html! {
        @if let Some(error) = error { p.dashboard-error-message role="alert" { (error) } }
    }
}

impl Compose<'_> {
    pub fn page(&self, page: &Page) -> Html {
        let (heading, label, submit) = match (self.post_id, self.comment_id) {
            (Some(_), Some(_)) => ("Reply to comment", "Reply", "Post reply"),
            (Some(_), None) => ("Comment on post", "Comment", "Post comment"),
            _ => ("Create post", "Body (optional)", "Create post"),
        };
        let action = match (self.post_id, self.comment_id) {
            (Some(post), Some(comment)) => format!("/reddit/reply/{post}/{comment}"),
            (Some(post), None) => format!("/reddit/reply/{post}"),
            _ => "/reddit/submit".into(),
        };
        let is_reply = self.post_id.is_some();
        let content = html! {
            div.hero {
                h1 { (heading) }
                (alert(self.error))
                @if let (Some(post), Some(comment)) = (self.post_id, self.comment_id) {
                    a href={ "/comments/" (post) "/comment/" (comment) } { "View parent comment" }
                } @else if let Some(post) = self.post_id {
                    a href={ "/comments/" (post) } { "View post" }
                }
                form.reddit-composer action=(action) method="post" {
                    (page.csrf_field())
                    @if !is_reply {
                        label for="community" { "Community" }
                        input #community type="text" name="sr" value=(self.community) placeholder="r/community" required;
                        label for="post-title" { "Title" }
                        input #post-title type="text" name="title" maxlength="300" value=(self.title) required;
                        fieldset.post-kind {
                            legend { "Post type" }
                            label { input type="radio" name="kind" value="self" checked[!self.is_link]; " Text" }
                            label { input type="radio" name="kind" value="link" checked[self.is_link]; " Link" }
                        }
                        div.link-field {
                            label for="post-url" { "Link URL" }
                            input #post-url type="text" inputmode="url" name="url" value=(self.url) placeholder="https://";
                        }
                    }
                    div.text-field {
                        label for="post-body" { (label) }
                        textarea #post-body name="text" rows="6" maxlength=(if is_reply { COMMENT_LENGTH } else { POST_LENGTH }) required[is_reply] { (self.text) }
                    }
                    button type="submit" { (submit) }
                }
                (script(include_str!("scripts/compose.js")))
            }
        };
        page.layout(heading, &Here::default(), content)
    }
}

/// Edits or deletes the reader's own post, or, with `comment_id`, comment.
pub struct Edit<'a> {
    pub post_id: &'a str,
    pub comment_id: Option<&'a str>,
    pub deleting: bool,
    pub error: Option<&'a str>,
    pub text: &'a str,
}

impl Edit<'_> {
    pub fn page(&self, page: &Page) -> Html {
        let post = self.post_id;
        let (thing, label, path, back) = match self.comment_id {
            Some(comment) => {
                ("comment", "Comment", format!("{post}/{comment}"), format!("/comments/{post}/comment/{comment}"))
            }
            None => ("post", "Text", post.to_string(), format!("/comments/{post}")),
        };
        let heading = format!("{} {thing}", if self.deleting { "Delete" } else { "Edit" });
        let is_comment = self.comment_id.is_some();
        let content = html! {
            div.hero {
                h1 { (heading) }
                (alert(self.error))
                a href=(back) { "View " (thing) }
                @if self.deleting {
                    p { "Delete this " (thing) " on Reddit? This cannot be undone." }
                    form.reddit-composer action={ "/reddit/delete/" (path) } method="post" {
                        (page.csrf_field())
                        button.danger-btn type="submit" { "Delete " (thing) }
                    }
                } @else {
                    form.reddit-composer action={ "/reddit/edit/" (path) } method="post" {
                        (page.csrf_field())
                        div.text-field {
                            label for="post-body" { (label) }
                            textarea #post-body name="text" rows="6" maxlength=(if is_comment { COMMENT_LENGTH } else { POST_LENGTH }) required[is_comment] { (self.text) }
                        }
                        button type="submit" { "Save" }
                    }
                }
            }
        };
        page.layout(&heading, &Here::default(), content)
    }
}

/// Delete all or Edit all asks here before it starts, for readers without
/// scripts; the dashboard's prompt asks everyone else.
pub struct StartCleanup<'a> {
    /// The text for Edit all; Delete all has none.
    pub text: Option<&'a str>,
    pub include_comments: bool,
    /// The name of the Reddit account it works on.
    pub account: Option<&'a str>,
}

impl StartCleanup<'_> {
    pub fn page(&self, page: &Page) -> Html {
        let things = if self.include_comments { "post and comment" } else { "post" };
        let whose = self.account.map_or("your Reddit account".into(), |name| format!("u/{name}"));
        let (action, heading) = match self.text {
            None => ("delete", "Delete all reddit posts"),
            Some(_) => ("edit", "Edit all reddit posts"),
        };
        let content = html! {
            div.hero {
                h1 { (heading) }
                @if let Some(text) = self.text {
                    p { "Replace the text of every text " (things) " of " (whose) " with the text below? The old text cannot be brought back." }
                    pre.cleanup-text { (text) }
                } @else {
                    p { "Delete every " (things) " of " (whose) " on Reddit? This cannot be undone." }
                }
                form action="/reddit/cleanup" method="POST" {
                    (page.csrf_field())
                    input type="hidden" name="action" value=(action);
                    input type="hidden" name="text" value=(self.text.unwrap_or(""));
                    @if self.include_comments { input type="hidden" name="includeComments" value="1"; }
                    input type="hidden" name="confirmed" value="1";
                    button.danger-btn type="submit" { (heading) }
                }
                p { a href="/dashboard#reddit-cleanup" { "Cancel" } }
            }
        };
        page.layout(heading, &Here::named("preferences", "/dashboard"), content)
    }
}
