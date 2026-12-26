//! A post's own page, with its comments, and parts of a thread.
use super::comment::{Comments, is_own};
use super::format::{
    compact_count, day, decode_entities, plural, safe_external_url, short_number, time_ago, whole_number,
};
use super::layout::{Here, Tab, script};
use super::media::{
    gallery_items, has_thumbnail, is_gallery, is_image, is_link, is_media, is_text, is_video, post_data,
};
use super::parts::{join_button, link_flair, overflow_menu, points, save_button, save_menu_item, share_pill};
use super::post::{self_post_icon, stamps, submitted};
use super::{Page, icons};
use crate::js::{Json, number, show, show_number};
use maud::{Html, html};
use serde_json::Value;

pub struct Thread<'a> {
    pub post: &'a Value,
    pub comments: &'a [Value],
    pub sort: &'a str,
    pub is_subscribed: bool,
    /// The name of the Reddit account the reader writes as.
    pub account: Option<&'a str>,
    /// The feed the reader came from.
    pub from: Option<&'a str>,
}

/// The post's own addresses and what the reader can do with it.
struct Links {
    name: String,
    community: String,
    reddit: String,
    edit: Option<String>,
    delete: Option<String>,
    can_save: bool,
    is_saved: bool,
}

impl Thread<'_> {
    fn links(&self, page: &Page) -> Links {
        let post = self.post;
        let id = show(post.at("id"));
        let name = format!("t3_{id}");
        // The reader's own post: a text post's text can be edited, unless
        // archived, and any post deleted.
        let is_own = is_own(page, self.account, post);
        let editable = is_own && post.is("is_self") && !post.is("archived");
        Links {
            community: format!("/r/{}?sort={}&view={}", show(post.at("subreddit")), page.sort(), page.view()),
            reddit: format!("https://www.reddit.com{}", show(post.at("permalink"))),
            edit: editable.then(|| format!("/reddit/edit/{id}")),
            delete: is_own.then(|| format!("/reddit/delete/{id}")),
            can_save: page.can_save(),
            is_saved: page.has_saved(&name),
            name,
        }
    }

    pub fn page(&self, page: &Page) -> Html {
        let post = self.post;
        let id = show(post.at("id"));
        let community = show(post.at("subreddit"));
        let links = self.links(page);
        let count = post.at("num_comments");
        let closed = post.is("locked") || post.is("archived");
        let comments = Comments { page, post_id: &id, sort: self.sort, account: self.account, locked: closed };
        let here = Here {
            name: &community,
            href: links.community.clone(),
            current: community.to_lowercase(),
            subreddit: Some(&community),
            tabs: vec![Tab {
                label: "comments",
                href: format!("/comments/{id}?sort={}&view={}", page.sort(), page.view()),
                selected: true,
            }],
        };
        let body = html! {
            body.post-page data-theme=[page.user_theme()] {
                main #content {
                    (page.header(&here))
                    div.page-content {
                        div.hero.post-hero {
                            (self.phone_head(page, &links))
                            (page.midcol(Some(points(post)), post.is("hide_score"), post, &links.name))
                            div.thumbnail.d-only { (self.thumbnail(page)) }
                            @if is_media(post) {
                                button.expando-button.d-only.(if is_video(post) { "video" } else if is_gallery(post) { "gallery" } else { "image" }) type="button" onclick="togglePostMedia(this)" aria-controls="post-media" aria-expanded="true" aria-label="Collapse media" {}
                            }
                            (self.title(&links))
                            (self.buttons(&links))
                            (page.flair(post))
                            (self.media(page))
                            @if let Some(text) = post_data(post).text("selftext_html") {
                                div.self-text { (Html::from_already_escaped(page.reddit_html(text))) }
                            }
                            @if links.edit.is_some() {
                                // The text as written, which the edit form
                                // starts from.
                                template.edit-source { (show(post.at("selftext"))) }
                            }
                            div.m-post-actions.m-only {
                                (page.vote_pill(post.at("ups"), &links.name, post, false))
                                span.m-pill.m-comments aria-label={ (short_number(count)) " comments" } {
                                    span.m-pill-icon { (icons::COMMENT) }
                                    span { (compact_count(count)) }
                                }
                                (share_pill(&links.reddit, &decode_entities(&show(post.at("title")))))
                            }
                            hr;
                        }
                        div #comments.comments-container data-infinite-scroll=[page.infinite_scroll().then_some("1")] {
                            div.panestack-title.d-only {
                                span.title { "all " (show(count)) " " (plural(count, "comment")) }
                            }
                            // A comment on the post itself. replies.js posts it
                            // in place and puts it first; without scripts it
                            // goes to the new comment's thread.
                            @if page.can_write && !closed {
                                form.inline-reply.post-comment action={ "/reddit/reply/" (id) } method="post" {
                                    (page.csrf_field())
                                    textarea name="text" rows="4" maxlength="10000" required aria-label="Comment on this post" placeholder="Add a comment" {}
                                    div.inline-reply-actions {
                                        button type="submit" { "Comment" }
                                        span.inline-reply-status role="status" {}
                                    }
                                }
                            }
                            (comments.list(self.comments, 0))
                        }
                        // Fold stickied moderator comments on phones only, as
                        // reddit does; desktop keeps every comment open.
                        (script(include_str!("scripts/thread-fold.js")))
                    }
                    (self.sidebar(page, &id, &community))
                }
            }
        };
        page.document(&show(post.at("title")), script(include_str!("scripts/thread.js")), body)
    }

    fn phone_head(&self, page: &Page, links: &Links) -> Html {
        let post = self.post;
        let community = show(post.at("subreddit"));
        html! {
            div.m-post-head.m-only {
                (page.community_avatar(post.at("sr_detail"), &links.community))
                div.m-post-head-text {
                    div.m-post-head-line {
                        a.m-post-head-sub href=(links.community) { "r/" (community) }
                        span.m-post-head-time { (time_ago(post.at("created"))) }
                    }
                    div.m-post-head-line { span.m-post-head-author { "u/" (show(post.at("author"))) } }
                }
                div.m-post-head-end {
                    @if !self.is_subscribed { (join_button(&community, false, true)) }
                    (overflow_menu("Post options", false, html! {
                        @if links.can_save { (save_menu_item(&links.name, links.is_saved)) }
                        @if let Some(edit) = &links.edit {
                            a.m-menu-item.own-action href=(edit) data-inline-edit { (icons::EDIT) span { "Edit" } }
                        }
                        @if let Some(delete) = &links.delete {
                            a.m-menu-item.own-action href=(delete) data-inline-delete { (icons::DELETE) span { "Delete" } }
                        }
                        @if let Some(from) = self.from {
                            a.m-menu-item href={ (from) "#" (show(post.at("id"))) } { (icons::ARROW_UP) span { "Back to feed" } }
                        }
                        a.m-menu-item href=(links.reddit) { (icons::EXTERNAL) span { "Open on Reddit" } }
                        @if is_link(post) {
                            a.m-menu-item href=[safe_external_url(post.at("url"))] { (icons::LINK) span { "Open link" } }
                        }
                    }))
                }
            }
        }
    }

    fn thumbnail(&self, page: &Page) -> Html {
        let post = self.post;
        let source = if is_gallery(post) {
            if post.is("over_18") && !page.shows_nsfw() {
                Some("/nsfw.svg".into())
            } else if post.is("spoiler") {
                Some("/spoiler.svg".into())
            } else {
                gallery_items(post).first().map(|item| page.media_url(&item.url))
            }
        } else if is_media(post) || has_thumbnail(post) {
            page.thumbnail(post, page.high_res(), page.shows_nsfw())
        } else {
            None
        };
        let external = safe_external_url(post.at("url"));
        let open_label = format!("Open {}", show(post.at("domain")));
        match source.filter(|url| !url.is_empty()) {
            Some(url) if is_link(post) => {
                html! { a href=[external] aria-label=(open_label) { img src=(url) alt=""; } }
            }
            Some(url) => html! { img src=(url) alt=""; },
            None if is_text(post) => html! { span.self-post-link aria-hidden="true" { (self_post_icon(false)) } },
            None if is_link(post) => {
                html! { a.link-preview href=[external] aria-label=(open_label) { (icons::LINK) } }
            }
            None => html! {},
        }
    }

    fn title(&self, links: &Links) -> Html {
        let post = self.post;
        let author = show(post.at("author"));
        let domain = show(post.at("domain"));
        let flair_left = post.at("sr_detail").at("link_flair_position") == "left";
        html! {
            h2.post-title {
                @if flair_left { (link_flair(post)) }
                // Reddit escapes <, > and & in its JSON unless asked for
                // raw_json, which reddont never does, so the title's entities
                // show as text.
                span.title-text { (Html::from_already_escaped(show(post.at("title")))) }
                @if !flair_left { (link_flair(post)) }
                span.domain.d-only {
                    "("
                    @if is_text(post) {
                        a href=(links.community) { (domain) }
                    } @else {
                        a href=[safe_external_url(post.at("url"))] { (domain) }
                    }
                    ")"
                }
            }
            p.tagline.d-only {
                (submitted(post))
                @if author == "[deleted]" {
                    span.author { "[deleted]" }
                } @else {
                    a.author.moderator[post.at("distinguished") == "moderator"] href={ "https://www.reddit.com/user/" (author) } { (author) }
                }
            }
        }
    }

    fn buttons(&self, links: &Links) -> Html {
        let post = self.post;
        let count = post.at("num_comments");
        html! {
            ul.flat-list.buttons.d-only {
                (stamps(post.is("over_18"), post.is("spoiler")))
                li { a href="#comments" { (show(count)) " " (plural(count, "comment")) } }
                li {
                    button type="button" onclick="sharePost(this)" data-url=(links.reddit) data-title=(decode_entities(&show(post.at("title")))) { "share" }
                }
                @if links.can_save { li { (save_button(&links.name, links.is_saved)) } }
                @if let Some(edit) = &links.edit {
                    li.own-action { a href=(edit) data-inline-edit { "edit" } }
                }
                @if let Some(delete) = &links.delete {
                    li.own-action { a href=(delete) data-inline-delete { "delete" } }
                }
                li { a href=(links.reddit) { "reddit" } }
                @if !self.comments.is_empty() {
                    li { button type="button" onclick="toggleAllComments(this)" { "hide all child comments" } }
                }
            }
        }
    }

    fn media(&self, page: &Page) -> Html {
        let post = self.post;
        let is_media = is_media(post);
        let external = safe_external_url(post.at("url"));
        let has_preview = !post_data(post).at("preview").items("images").is_empty();
        let preview =
            page.thumbnail(post, page.high_res(), page.shows_nsfw()).filter(|url| has_preview && !url.is_empty());
        html! {
            div.image-viewer.main-content id=[is_media.then_some("post-media")] style=[is_media.then(|| page.media_frame(post, true)).flatten()] {
                @if is_gallery(post) {
                    (page.gallery(&gallery_items(post)))
                } @else if is_image(post) {
                    @let url = show(post_data(post).at("url"));
                    a href={ "/media/" (url) } { img.post-media src=(page.media_url(&url)); }
                } @else if is_video(post) {
                    @let video = page.video(post);
                    @let source = video.source();
                    video.expanded-video.post-media playsinline webkit-playsinline controls preload="metadata" onpointerdown="initVideoPlayer(this, false)" onkeydown="initVideoPlayer(this, false)" onplay="initVideoPlayer(this, true)" src=[source] data-fallback-url=[source] data-hls-url=(video.hls) data-dash-url=(video.dash) poster=(video.poster) {}
                } @else if is_link(post) {
                    @if let Some(preview) = preview {
                        a.m-link-preview.m-only href=[external] { img src=(preview) alt="" loading="lazy"; }
                    }
                    a.m-post-url.m-only href=[external] { (show(post.at("url"))) }
                }
            }
        }
    }

    fn sidebar(&self, page: &Page, id: &str, community: &str) -> Html {
        let post = self.post;
        let points = points(post);
        html! {
            aside.side.d-only {
                (page.search_box(Some(community)))
                div.linkinfo {
                    p.date { "this post was submitted on " (day(post.at("created"))) }
                    p.score {
                        span.number { (whole_number(points)) }
                        " " span.word { (plural(points, "point")) }
                        @if post.is("upvote_ratio") {
                            " (" (show_number((number(post.at("upvote_ratio")) * 100.0 + 0.5).floor())) "% upvoted)"
                        }
                    }
                    label.shortlink {
                        "shortlink:"
                        input type="text" readonly value={ "https://redd.it/" (id) } onclick="this.select()";
                    }
                }
                (page.titlebox(post.at("sr_detail"), community, self.is_subscribed, None))
            }
        }
    }
}

impl Comments<'_> {
    /// Part of a thread on a page of its own.
    pub fn page(&self, comments: &[Value]) -> Html {
        let page = self.page;
        let thread = format!("/comments/{}", self.post_id);
        let content = html! {
            div.comments-container data-infinite-scroll=[page.infinite_scroll().then_some("1")] {
                a href={ (thread) "?sort=" (self.sort) } { "← back to parent thread" }
                @if comments.is_empty() {
                    div { p { "No more comments are available here." } }
                } @else {
                    (self.list(comments, 0))
                }
            }
        };
        page.layout("more comments", &Here::named("comments", thread.as_str()), content)
    }
}
