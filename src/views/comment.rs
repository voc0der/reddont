//! A thread's comments.
use super::format::{decode_entities, iso, plural, time_ago, time_ago_long, utc};
use super::parts::{author_class, overflow_menu, points, save_button, save_menu_item};
use super::post::{gilded, gilded_stamp};
use super::{Page, icons};
use crate::js::{Json, number, show, show_number};
use maud::{Html, html};
use serde_json::{Value, json};

/// The comments of one thread, or of several listed away from theirs.
pub struct Comments<'a> {
    pub page: &'a Page,
    /// The ID of the post they're on.
    pub post_id: &'a str,
    pub sort: &'a str,
    /// The name of the Reddit account the reader writes as.
    pub account: Option<&'a str>,
    /// Whether the post is locked or archived, so nobody can reply.
    pub locked: bool,
}

/// The IDs of a comment's neighbours.
#[derive(Clone, Copy, Default)]
struct Beside<'a> {
    next: Option<&'a str>,
    previous: Option<&'a str>,
}

/// Where the reader edits and deletes their own comment.
struct Own {
    edit: Option<String>,
    delete: String,
}

fn is_deleted(data: &Value) -> bool {
    data.at("collapsed_reason_code") == "DELETED" || data.at("author") == "[deleted]"
}

fn replies(data: &Value) -> &[Value] {
    data.at("replies").at("data").items("children")
}

/// Reddit only offers to collapse a thread when replies are actually loaded,
/// not when the only child is a "more replies" stub.
fn has_loaded_replies(data: &Value) -> bool {
    replies(data).iter().any(|reply| reply.at("kind") == "t1")
}

/// Every reply below a comment, counting the ones behind "load more" stubs.
fn count_replies(data: &Value) -> f64 {
    let count = |reply: &Value| {
        let data = reply.at("data");
        if reply.at("kind") == "more" {
            Some(number(data.at("count"))).filter(|count| !count.is_nan()).unwrap_or(0.0)
        } else {
            1.0 + count_replies(data)
        }
    };
    replies(data).iter().map(count).sum()
}

fn id(thing: &Value) -> Option<&str> {
    thing.at("data").text("id")
}

fn reply_word(count: &Value) -> &'static str {
    if number(count) == 1.0 { "reply" } else { "replies" }
}

/// Whether this post or comment is the account's own, which its writer can edit
/// and delete.
pub(super) fn is_own(page: &Page, account: Option<&str>, thing: &Value) -> bool {
    let author = thing.text("author").filter(|author| *author != "[deleted]");
    page.can_write && author.zip(account).is_some_and(|(author, account)| author.eq_ignore_ascii_case(account))
}

impl Comments<'_> {
    /// Comments on one level, `depth` counting from 0 at the top; RES shades
    /// alternate levels.
    pub fn list(&self, comments: &[Value], depth: usize) -> Html {
        html! {
            @for (index, comment) in comments.iter().enumerate() {
                @let beside = Beside {
                    next: comments.get(index + 1).and_then(id),
                    previous: index.checked_sub(1).and_then(|index| id(&comments[index])),
                };
                @if comment.at("kind") == "more" {
                    (self.more(comment.at("data"), depth))
                } @else {
                    (self.comment(comment.at("data"), beside, depth))
                }
            }
        }
    }

    fn more(&self, data: &Value, depth: usize) -> Html {
        let children: Vec<String> = data.items("children").iter().map(show).collect();
        let count = data.at("count");
        let parent = data.text("parent_id");
        if children.is_empty() {
            // Empty child lists mark the depth limit: continue from the parent,
            // not the placeholder's synthetic ID (usually "_").
            let parent = parent.and_then(|name| name.strip_prefix("t1_"));
            let from = parent.map_or_else(|| show(data.at("id")), String::from);
            return html! {
                div.more.first[depth == 0] {
                    a href={ "/comments/" (self.post_id) "/comment/" (from) "?sort=" (self.sort) } { "continue this thread" }
                }
            };
        }
        html! {
            form.more.first[depth == 0] action={ "/comments/" (self.post_id) "/more" } method="post" {
                (self.page.csrf_field())
                input type="hidden" name="children" value=(children.join(","));
                input type="hidden" name="parent_id" value=(parent.map_or_else(|| format!("t3_{}", self.post_id), String::from));
                input type="hidden" name="count" value=(show(count));
                input type="hidden" name="depth" value=(depth);
                input type="hidden" name="sort" value=(self.sort);
                button type="submit" {
                    span.m-more-icon.m-only aria-hidden="true" { (icons::PLUS_CIRCLE) }
                    span.d-only { "load more comments" }
                    span.d-only.more-count { " (" (show(count)) " " (reply_word(count)) ")" }
                    span.m-only { (show(count)) " more " (reply_word(count)) }
                }
                span.more-status role="status" {}
            }
        }
    }

    /// Reddit folds some comments, e.g. a "comment score below threshold", with
    /// collapsed: true; the reason stays on a permalinked comment that Reddit
    /// opens. reddont folds the same ones unless the reader turned that off.
    fn is_folded(&self, data: &Value) -> bool {
        data.at("collapsed") == true && self.page.user.as_ref().is_none_or(|user| user.follow_reddit_collapse)
    }

    fn folded_reason<'d>(&self, data: &'d Value) -> Option<&'d str> {
        let reason = data.text("collapsed_reason").filter(|_| self.is_folded(data))?;
        Some(reason.trim()).filter(|reason| !reason.is_empty())
    }

    /// The reader's own comment can be edited, unless archived, and deleted.
    /// edits.js opens the edit form in place and asks before deleting; without
    /// it the links lead to pages that do the same.
    fn own(&self, data: &Value) -> Option<Own> {
        if is_deleted(data) || !is_own(self.page, self.account, data) {
            return None;
        }
        let path = format!("{}/{}", self.post_id, show(data.at("id")));
        Some(Own {
            edit: (!data.is("archived")).then(|| format!("/reddit/edit/{path}")),
            delete: format!("/reddit/delete/{path}"),
        })
    }

    fn comment(&self, data: &Value, beside: Beside, depth: usize) -> Html {
        let id = show(data.at("id"));
        let is_open = !self.is_folded(data);
        let replies = replies(data);
        // Reddit folds stickied moderator comments on mobile; see thread.rs.
        let folds_on_phones = data.is("stickied") && data.at("distinguished") == "moderator";
        let closed = self.locked || data.is("archived") || data.is("locked") || is_deleted(data);
        let reply = (self.page.can_write && !closed).then(|| format!("/reddit/reply/{}/{id}", self.post_id));
        let own = self.own(data);
        html! {
            div.comment.first[depth == 0].sticky[data.is("stickied")].has-replies[!replies.is_empty()].alt[depth % 2 == 1] data-fold=[folds_on_phones.then_some("1")] {
                details id=(id) open[is_open] {
                    summary.expand-comments {
                        (self.tagline(data))
                        (self.phone_head(data))
                    }
                    div.comment-content {
                        div.comment-body { (Html::from_already_escaped(self.page.reddit_html(&show(data.at("body_html"))))) }
                        @if own.as_ref().is_some_and(|own| own.edit.is_some()) {
                            // The text as written, which the edit form starts
                            // from.
                            template.edit-source { (show(data.at("body"))) }
                        }
                        (self.buttons(data, beside, reply.as_deref(), own.as_ref()))
                        (self.phone_actions(data, beside, reply.as_deref(), own.as_ref()))
                        @if !replies.is_empty() {
                            div.replies { (self.list(replies, depth + 1)) }
                        }
                    }
                }
            }
        }
    }

    /// old reddit's comment tagline. The [–] / [+] toggle, the "(N children)"
    /// note and Reddit's reason for folding come from CSS, following the
    /// comment's open state.
    fn tagline(&self, data: &Value) -> Html {
        let page = self.page;
        let name = format!("t1_{}", show(data.at("id")));
        let author = show(data.at("author"));
        let role = data.at("distinguished").as_str().filter(|role| matches!(*role, "moderator" | "admin"));
        let is_submitter = data.is("is_submitter");
        let points = points(data);
        let children = count_replies(data);
        html! {
            (page.midcol(None, false, data, &name))
            div.comment-info-container {
                p.tagline {
                    span.expand aria-hidden="true" {}
                    @if is_deleted(data) {
                        em.author { "[deleted]" }
                    } @else {
                        a class=(author_class(is_submitter, role)) href={ "https://www.reddit.com/user/" (author) } { (author) }
                    }
                    @if let Some(flair) = data.text("author_flair_text").map(decode_entities) {
                        span.flair title=(flair) { (flair) }
                    }
                    @if is_submitter || role.is_some() {
                        span.userattrs {
                            "["
                            @if is_submitter { span.submitter title="submitter" { "S" } }
                            @if is_submitter && role.is_some() { "," }
                            @if let Some(role) = role {
                                span.(role) title=(role) { @if role == "admin" { "A" } @else { "M" } }
                            }
                            "]"
                        }
                    }
                    @if let Some(reason) = self.folded_reason(data) {
                        span.collapsed-reason { (reason) }
                    }
                    @if data.is("score_hidden") {
                        span.score.score-hidden { "[score hidden]" }
                    } @else {
                        span.score data-vote-score=[page.can_write.then_some(&name)] data-score=[page.can_write.then(|| show(points))] {
                            (show(points)) " " (plural(points, "point"))
                        }
                    }
                    time datetime=(iso(data.at("created"))) title=(utc(data.at("created"))) { (time_ago_long(data.at("created"))) }
                    @if data.is("edited") {
                        span.edited-timestamp title=(utc(data.at("edited"))) { "* (last edited " (time_ago_long(data.at("edited"))) ")" }
                    }
                    @if data.is("stickied") {
                        span.stickied-tagline { "- stickied comment" }
                    }
                    @if let Some(times) = gilded(data) { (gilded_stamp(data, times)) }
                    @if children > 0.0 {
                        span.numchildren { "(" (show_number(children)) " " (if children == 1.0 { "child" } else { "children" }) ")" }
                    }
                }
            }
        }
    }

    fn buttons(&self, data: &Value, beside: Beside, reply: Option<&str>, own: Option<&Own>) -> Html {
        let page = self.page;
        let id = show(data.at("id"));
        let name = format!("t1_{id}");
        let permalink = show(data.at("permalink"));
        let parent = data.at("parent_id").as_str().and_then(|name| name.strip_prefix("t1_"));
        html! {
            ul.flat-list.buttons.d-only {
                li { a href={ "/comments/" (self.post_id) "/comment/" (id) } { "permalink" } }
                li { a href={ "https://www.reddit.com" (permalink) } { "reddit" } }
                @if page.can_save() { li { (save_button(&name, page.has_saved(&name))) } }
                @if let Some(own) = own {
                    @if let Some(edit) = &own.edit {
                        li.own-action { a href=(edit) data-inline-edit { "edit" } }
                    }
                    li.own-action { a href=(own.delete) data-inline-delete { "delete" } }
                }
                @if let Some(reply) = reply { li { a href=(reply) data-inline-reply { "reply" } } }
                @if let Some(parent) = parent { li { a href={ "#" (parent) } { "parent" } } }
                @if let Some(next) = beside.next {
                    li { a href={ "#" (next) } title="scroll to next comment" { "next" } }
                }
                @if let Some(previous) = beside.previous {
                    li { a href={ "#" (previous) } title="scroll to previous comment" { "prev" } }
                }
                @if is_deleted(data) {
                    li { a href={ "https://undelete.pullpush.io" (permalink) } { "undelete" } }
                }
                @if has_loaded_replies(data) {
                    li { button type="button" onclick="toggleChildComments(this)" { "hide child comments" } }
                }
            }
        }
    }

    fn phone_head(&self, data: &Value) -> Html {
        let author = show(data.at("author"));
        let separator = html! { span.m-meta-sep aria-hidden="true" { "•" } };
        html! {
            span.m-comment-head.m-only {
                span.m-comment-avatar aria-hidden="true" {
                    img src=(self.page.default_avatar(&author)) alt="" loading="lazy" onerror="this.style.visibility='hidden'";
                }
                span.m-comment-expand aria-hidden="true" { (icons::PLUS_CIRCLE) }
                span.m-comment-author { (author) }
                @if author == "AutoModerator" { span.m-app-badge { (icons::APP) "App" } }
                @if data.is("is_submitter") { span.m-op { "OP" } }
                @if data.at("distinguished") == "moderator" { span.m-mod { "MOD" } }
                (separator)
                span.m-comment-time { (time_ago(data.at("created"))) }
                @if data.is("edited") {
                    (separator)
                    span.m-comment-time { "Edited " (time_ago(data.at("edited"))) }
                }
                @if data.is("stickied") {
                    (separator)
                    span.m-comment-sticky { (icons::PIN) "Stickied comment" }
                }
                @if let Some(reason) = self.folded_reason(data) {
                    span.m-comment-collapsed-reason { (separator) (reason) }
                }
            }
        }
    }

    fn phone_actions(&self, data: &Value, beside: Beside, reply: Option<&str>, own: Option<&Own>) -> Html {
        let page = self.page;
        let name = format!("t1_{}", show(data.at("id")));
        let permalink = show(data.at("permalink"));
        let reddit_href = format!("https://www.reddit.com{permalink}");
        html! {
            div.m-comment-actions.m-only {
                @if has_loaded_replies(data) {
                    button.m-collapse type="button" onclick="this.closest('details').open = false" aria-label="Collapse thread" { (icons::MINUS_CIRCLE) }
                }
                (page.vote_pill(data.at("ups"), &name, data, true))
                a.m-comment-reply href=(reply.unwrap_or(&reddit_href)) data-inline-reply[reply.is_some()] {
                    span.m-pill-icon { (icons::COMMENT) }
                    span { "Reply" }
                }
                (overflow_menu("Comment options", true, html! {
                    @if page.can_save() { (save_menu_item(&name, page.has_saved(&name))) }
                    @if let Some(own) = own {
                        @if let Some(edit) = &own.edit {
                            a.m-menu-item.own-action href=(edit) data-inline-edit { (icons::EDIT) span { "Edit" } }
                        }
                        a.m-menu-item.own-action href=(own.delete) data-inline-delete { (icons::DELETE) span { "Delete" } }
                    }
                    @if let Some(next) = beside.next {
                        a.m-menu-item href={ "#" (next) } { (icons::ARROW_DOWN) span { "Next comment" } }
                    }
                    @if let Some(previous) = beside.previous {
                        a.m-menu-item href={ "#" (previous) } { (icons::ARROW_UP) span { "Previous comment" } }
                    }
                    a.m-menu-item href=(reddit_href) { (icons::EXTERNAL) span { "Open on Reddit" } }
                    @if is_deleted(data) {
                        a.m-menu-item href={ "https://undelete.pullpush.io" (permalink) } { (icons::UNDELETE) span { "Search on undelete" } }
                    }
                }))
            }
        }
    }
}

/// A comment listed away from its thread, on the saved page or among a user's
/// comments, as old reddit lists one: the post it's on, then the comment with
/// its usual buttons. It stays open even when Reddit folds it in its thread.
pub fn listed_comment(page: &Page, account: Option<&str>, comment: &Value) -> Html {
    let link = show(comment.at("link_id"));
    let post_id = link.strip_prefix("t3_").unwrap_or(&link);
    let community = show(comment.at("subreddit"));
    let mut open = comment.clone();
    open["collapsed"] = json!(false);
    let comments = Comments { page, post_id, sort: "confidence", account, locked: false };
    html! {
        article.saved-comment {
            p.saved-comment-parent {
                a.saved-comment-title href={ "/comments/" (post_id) "?view=" (page.view()) } {
                    @if comment.is("link") { (decode_entities(&show(comment.at("link").at("title")))) } @else { "a post" }
                }
                " in "
                a href={ "/r/" (community) "?view=" (page.view()) } { "r/" (community) }
            }
            (comments.comment(&open, Beside::default(), 0))
        }
    }
}
