//! A post in a listing.
use super::format::{
    compact_count, decode_entities, iso, plural, safe_external_url, short_number, time_ago, time_ago_long, utc,
};
use super::media::{
    GalleryItem, Thumbnail, gallery_items, has_thumbnail, is_gallery, is_image, is_link, is_media, is_text, is_video,
    post_data, self_text,
};
use super::parts::{
    author_class, join_button, link_flair, overflow_menu, points, save_button, save_menu_item, share_pill,
};
use super::{Page, icons};
use crate::js::{Json, encode_component, number, show, show_number};
use maud::{Html, html};
use serde_json::Value;

/// A listing of posts: what each of them needs to know about the feed.
pub struct Posts<'a> {
    pub page: &'a Page,
    /// The feed's community, or several joined with "+".
    pub subreddit: Option<&'a str>,
    /// The reader's subscriptions, in lower case.
    pub subscribed: &'a [String],
    pub current_url: &'a str,
}

/// The outline shown in place of a text post's thumbnail.
pub fn self_post_icon(hidden: bool) -> Html {
    html! {
        svg.self-post-icon viewBox="0 0 24 24" aria-hidden=[hidden.then_some("true")] {
            path d="M6.5 5.5h11A2.5 2.5 0 0 1 20 8v7a2.5 2.5 0 0 1-2.5 2.5H11l-4.75 3v-3A2.5 2.5 0 0 1 4 15V8a2.5 2.5 0 0 1 2.5-2.5Z" {}
            path.self-post-icon-lines d="M8 9h8M8 12h8M8 15h5" {}
        }
    }
}

pub fn submitted(post: &Value) -> Html {
    let (created, edited) = (post.at("created"), post.at("edited"));
    html! {
        "submitted " time datetime=(iso(created)) title=(utc(created)) { (time_ago_long(created)) }
        @if post.is("edited") {
            " " span.edited-timestamp title=(utc(edited)) { "* (last edited " (time_ago_long(edited)) ")" }
        }
        " by "
    }
}

pub fn stamps(nsfw: bool, spoiler: bool) -> Html {
    html! {
        @if nsfw {
            li { span.stamp.nsfw-stamp title="Adult content: Not Safe For Work" { "nsfw" } }
        }
        @if spoiler {
            li { span.stamp.spoiler-stamp { "spoiler" } }
        }
    }
}

/// How many times something was gilded, once it was.
pub fn gilded(thing: &Value) -> Option<f64> {
    Some(number(thing.at("gilded"))).filter(|times| *times > 0.0)
}

pub fn gilded_stamp(thing: &Value, times: f64) -> Html {
    html! {
        span.gilded-stamp title={ "gilded " (show_number(times)) " " (plural(thing.at("gilded"), "time")) } {
            "★" @if times > 1.0 { (show_number(times)) }
        }
    }
}

/// Text hidden behind a button until the reader asks for it.
fn sensitive_button(id: &str, card: bool, nsfw: bool) -> Html {
    let (reveal, hide) =
        if nsfw { ("Reveal NSFW text", "Hide NSFW text") } else { ("Reveal spoiler text", "Hide spoiler text") };
    html! {
        button.self-text-spoiler.card[card] type="button" onclick="toggleSensitiveText(this)" aria-controls=(id) aria-expanded="false" data-reveal-label=(reveal) data-hide-label=(hide) {
            span.sensitive-text-label { (reveal) }
        }
    }
}

/// The size desktop.css gives the player before its poster loads.
fn video_size(post: &Value) -> Option<String> {
    let video = post_data(post).at("secure_media").at("reddit_video");
    let (width, height) = (number(video.at("width")), number(video.at("height")));
    (width > 0.0 && height > 0.0)
        .then(|| format!("--video-width:{};--video-height:{}", show_number(width), show_number(height)))
}

impl Page {
    pub(super) fn gallery(&self, items: &[GalleryItem]) -> Html {
        html! {
            div.gallery-controls.d-only {
                button.gallery-step type="button" onclick="galleryStep(this, -1)" aria-label="Previous image" { "‹" }
                span.gallery-count { "1 of " (items.len()) }
                button.gallery-step type="button" onclick="galleryStep(this, 1)" aria-label="Next image" { "›" }
            }
            div.gallery {
                @for item in items {
                    div.gallery-item.is-current[item.number == 1] {
                        a href={ "/media/" (item.url) } { img src=(self.media_url(&item.url)) loading="lazy"; }
                        div.gallery-item-idx { (item.number) "/" (item.total) }
                    }
                }
            }
        }
    }
}

impl Posts<'_> {
    /// `rank` numbers the post in a listing, as old reddit does on desktop.
    pub fn post(&self, post: &Value, rank: Option<usize>) -> Html {
        let page = self.page;
        let view = page.view();
        let card = page.is_card();
        let id = show(post.at("id"));
        let name = format!("t3_{id}");
        let community = show(post.at("subreddit"));
        let author = show(post.at("author"));
        let domain = show(post.at("domain"));
        let from = encode_component(self.current_url);
        let comments_href = format!("/comments/{id}?from={from}&sort={}&view={view}", page.sort());
        let community_href = format!("/r/{community}?view={view}");
        let reddit_href = format!("https://www.reddit.com{}", show(post.at("permalink")));
        let external = safe_external_url(post.at("url"));
        let title = decode_entities(&show(post.at("title")));

        let content = post_data(post);
        let (text_post, link_post) = (is_text(post), is_link(post));
        let self_text = self_text(post);
        let nsfw = content.at("over_18") == true || post.at("over_18") == true;
        let spoiler = content.at("spoiler") == true || post.at("spoiler") == true;
        let sensitive = nsfw || spoiler;

        // Single-subreddit feeds credit the author, every other feed the
        // community.
        let feed = self.subreddit.filter(|name| !name.contains('+')).unwrap_or("").to_lowercase();
        let credit_community = matches!(feed.as_str(), "" | "all" | "popular") || community.to_lowercase() != feed;
        let show_join = credit_community && !self.subscribed.contains(&community.to_lowercase());
        let link_thumb = link_post && has_thumbnail(post);
        let toggle = format!("toggleDetails('{id}')");
        let is_open = card && (is_media(post) || link_post);
        // RES's expando button opens media and text posts in place.
        let expando = if is_video(post) {
            Some("video")
        } else if is_gallery(post) {
            Some("gallery")
        } else if is_image(post) {
            Some("image")
        } else {
            (text_post && self_text.is_some()).then_some("selftext")
        };
        // Within a subreddit, old reddit honours its flair-on-the-left setting.
        let flair_left = !credit_community && post.at("sr_detail").at("link_flair_position") == "left";
        let saved = page.has_saved(&name);
        let gilded = gilded(post);
        let role = post.at("distinguished").as_str().filter(|role| matches!(*role, "moderator" | "admin"));
        let comment_count = post.at("num_comments");

        html! {
            article.post {
                div.post-container.(view).sticky[post.is("stickied")] {
                    @if let Some(rank) = rank { span.rank.d-only { (rank) } }
                    (page.midcol(Some(points(post)), post.is("hide_score"), post, &name))
                    div.post-info {
                        div.post-text.(view) {
                            div.m-post-meta.m-only {
                                @if credit_community {
                                    (page.community_avatar(post.at("sr_detail"), &community_href))
                                    a.m-meta-name href=(community_href) { "r/" (community) }
                                } @else {
                                    span.m-meta-avatar aria-hidden="true" {
                                        img src=(page.default_avatar(&author)) alt="" loading="lazy" onerror="this.style.visibility='hidden'";
                                    }
                                    span.m-meta-name { "u/" (author) }
                                }
                                span.m-meta-sep aria-hidden="true" { "•" }
                                span.m-meta-time { (time_ago(post.at("created"))) }
                                @if post.is("stickied") {
                                    span.m-meta-pin title="Pinned" { (icons::PIN) }
                                }
                                span.m-meta-end {
                                    @if show_join { (join_button(&community, false, true)) }
                                    (overflow_menu("Post options", true, html! {
                                        @if page.can_save() { (save_menu_item(&name, saved)) }
                                        a.m-menu-item href=(reddit_href) { (icons::EXTERNAL) span { "Open on Reddit" } }
                                        @if link_post {
                                            a.m-menu-item href=[external] { (icons::LINK) span { "Open link" } }
                                        }
                                        @if credit_community {
                                            a.m-menu-item href=(community_href) { (icons::COMMUNITIES) span { "Go to r/" (community) } }
                                        }
                                    }))
                                }
                            }
                            p.tagline.post-meta {
                                (submitted(post))
                                @if author == "[deleted]" {
                                    span.author { "[deleted]" }
                                } @else {
                                    a class=(author_class(false, role)) href={ "https://www.reddit.com/user/" (author) } { (author) }
                                }
                                @if role == Some("moderator") {
                                    span.userattrs { " [" span.moderator { "M" } "]" }
                                }
                                @if credit_community {
                                    " to " a.subreddit href=(community_href) { "r/" (community) }
                                }
                                @if post.is("stickied") {
                                    " " span.stickied-tagline title="selected by this subreddit's moderators" { "announcement" }
                                }
                            }
                            div.title-container.(view) {
                                @if flair_left { (link_flair(post)) }
                                a.(view) href=(comments_href) { (Html::from_already_escaped(show(post.at("title")))) }
                                @if !flair_left { (link_flair(post)) }
                                span.domain {
                                    "("
                                    @if link_post {
                                        a.external-action href=[external] { (domain) }
                                    } @else if text_post {
                                        a href=(community_href) { (domain) }
                                    } @else {
                                        a href=[external] { (domain) }
                                    }
                                    ")"
                                }
                            }
                            (page.flair(post))
                            @if link_post {
                                a.m-post-url.m-only href=[external] { (show(post.at("url"))) }
                            }
                            @if let (true, false, Some(text)) = (card, is_media(post), self_text) {
                                @let text_id = format!("card_text_{id}");
                                div.self-text-overflow.card {
                                    @if sensitive { (sensitive_button(&text_id, true, nsfw)) }
                                    div.self-text.card id=[sensitive.then_some(&text_id)] hidden[sensitive] {
                                        (Html::from_already_escaped(page.reddit_html(text)))
                                    }
                                }
                            }
                            ul.flat-list.buttons.d-only {
                                (stamps(nsfw, spoiler))
                                li {
                                    a.comments href=(comments_href) {
                                        @if number(comment_count) > 0.0 { (show(comment_count)) " " (plural(comment_count, "comment")) }
                                        @else { "comment" }
                                    }
                                }
                                li { button type="button" onclick="sharePost(this)" data-url=(reddit_href) data-title=(title) { "share" } }
                                @if page.can_save() { li { (save_button(&name, saved)) } }
                                li { a href=(reddit_href) { "reddit" } }
                                @if let Some(times) = gilded { li { (gilded_stamp(post, times)) } }
                            }
                            div.post-actions {
                                (page.vote_pill(post.at("ups"), &name, post, false))
                                a.action-chip href=(comments_href) aria-label={ (short_number(comment_count)) " comments" } {
                                    span.m-pill-icon.m-only { (icons::COMMENT) }
                                    span.m-only { (compact_count(comment_count)) }
                                }
                                @if let Some(times) = gilded {
                                    span.action-chip.gilded aria-label={ (show_number(times)) " awards" } { (show_number(times)) " ☆" }
                                }
                                (share_pill(&reddit_href, &title))
                            }
                        }
                        // Phones in card view show media full width instead of a
                        // thumbnail, except for link posts; desktop always keeps
                        // old reddit's thumbnail.
                        div.media-preview.self-post-preview[text_post].no-thumb[link_post && !link_thumb].d-only[card && !link_thumb] {
                            (self.thumbnail(post, &toggle, &comments_href))
                        }
                    }
                    @if let Some(kind) = expando {
                        button.expando-button.d-only.(kind) type="button" onclick=(toggle) aria-controls=(id) aria-expanded=(is_open) aria-label={ "Expand " (if kind == "selftext" { "text" } else { kind }) } {}
                    }
                    details id=(id) open[is_open] .(view).self-post-details[text_post].link-details[link_post] {
                        summary.expand-post { "expand media" }
                        @if let (true, Some(text)) = (text_post, self_text) {
                            @let text_id = format!("preview_text_{id}");
                            div.self-post-body.self-text {
                                @if sensitive { (sensitive_button(&text_id, false, nsfw)) }
                                div.self-post-content id=[sensitive.then_some(&text_id)] hidden[sensitive] {
                                    (Html::from_already_escaped(page.reddit_html(text)))
                                }
                            }
                        } @else {
                            (self.media(post, !sensitive, is_open))
                        }
                        @if view == "compact" && !text_post {
                            button.close-media type="button" onclick=(toggle) { "close" }
                        }
                    }
                }
            }
        }
    }

    /// The small picture beside the title, which opens the post's media.
    fn thumbnail(&self, post: &Value, toggle: &str, comments_href: &str) -> Html {
        let page = self.page;
        let (high_res, shows_nsfw) = (page.high_res(), page.shows_nsfw());
        let on_key = format!("if(event.key === 'Enter' || event.key === ' '){{event.preventDefault();{toggle}}}");
        let button = |thumb: Thumbnail, label: &str| {
            html! {
                // Hidden thumbnails (card view on phones) must not download.
                img src=[thumb.src] srcset=[thumb.srcset] sizes=[thumb.sizes] loading=[page.is_card().then_some("lazy")] onclick=(toggle) onkeydown=(on_key) tabindex="0" role="button" aria-label=(label);
            }
        };
        let external = safe_external_url(post.at("url"));
        let open_label = format!("Open {}", show(post.at("domain")));
        if is_gallery(post) {
            let thumb = if post.is("over_18") && !shows_nsfw {
                Thumbnail::of("/nsfw.svg")
            } else if post.is("spoiler") {
                Thumbnail::of("/spoiler.svg")
            } else {
                page.thumbnail_image(post, high_res, true)
            };
            button(thumb, "Expand gallery")
        } else if is_image(post) {
            button(page.thumbnail_image(post, high_res, shows_nsfw), "Expand image")
        } else if is_video(post) {
            let video = page.video(post);
            let (first, second) =
                if high_res { (video.fallback, video.scrubber) } else { (video.scrubber, video.fallback) };
            let (source, alternate) = if first.is_empty() { (second, first) } else { (first, second) };
            let source = Some(source).filter(|url| !url.is_empty());
            let alternate = Some(alternate).filter(|url| !url.is_empty());
            html! {
                video.preview-video playsinline webkit-playsinline muted loop preload="none" onclick=(toggle) onkeydown=(on_key) src=[&source] data-preview-src=[&source] data-preview-fallback-src=[&alternate] poster=(page.video_poster(post, 320.0)) tabindex="0" role="button" aria-label="Expand video" {}
            }
        } else if is_link(post) && has_thumbnail(post) {
            let thumb = page.thumbnail_image(post, high_res, shows_nsfw);
            html! {
                a href=[external] aria-label=(open_label) {
                    img src=[thumb.src] srcset=[thumb.srcset] sizes=[thumb.sizes] loading="lazy";
                    span.m-thumb-badge.m-only aria-hidden="true" { (icons::EXTERNAL) }
                }
            }
        } else if is_link(post) {
            html! { a.link-preview href=[external] aria-label=(open_label) { (icons::LINK) } }
        } else if is_text(post) {
            html! {
                a.self-post-link href=(comments_href) aria-label="Open discussion" { (self_post_icon(true)) }
                @if self_text(post).is_some() {
                    button.self-post-expando type="button" onclick=(toggle) aria-controls=(show(post.at("id"))) aria-expanded="false" aria-label="Preview text post" {
                        span.expando-icon aria-hidden="true" { "+" }
                    }
                }
            }
        } else {
            html! {}
        }
    }

    /// The post's media, full size, once it's expanded.
    fn media(&self, post: &Value, with_backdrop: bool, is_open: bool) -> Html {
        let page = self.page;
        let covered =
            page.is_card() && is_media(post) && (post.is("spoiler") || (post.is("over_18") && !page.shows_nsfw()));
        html! {
            div.image-viewer style=[page.media_frame(post, with_backdrop)] {
                @if covered {
                    @let cover = format!("spoiler_{}", show(post.at("id")));
                    div.spoiler id=(cover) onclick={ "javascript:document.getElementById('" (cover) "').style.display = 'none';" } {
                        h2 { @if post.is("over_18") { "nsfw" } @else { "spoiler" } }
                    }
                }
                @if is_gallery(post) {
                    (page.gallery(&gallery_items(post)))
                } @else if is_image(post) {
                    @let url = show(post.at("url"));
                    a href={ "/media/" (url) } { img src=(page.media_url(&url)) loading="lazy"; }
                } @else if is_video(post) {
                    @let video = page.video(post);
                    @let source = video.source();
                    @let poster = Some(&video.poster).filter(|poster| !poster.is_empty());
                    video.expanded-video style=[video_size(post)] playsinline webkit-playsinline controls muted preload="none" onpointerdown="initVideoPlayer(this, false)" onkeydown="initVideoPlayer(this, false)" onplay="initVideoPlayer(this, true)" src=[source] data-fallback-url=[source] data-hls-url=(video.hls) data-dash-url=(video.dash) poster=[is_open.then_some(&video.poster)] data-poster=[poster.filter(|_| !is_open)] {}
                } @else if is_link(post) {
                    a.expanded-link href=[safe_external_url(post.at("url"))] { "Open " (show(post.at("domain"))) " ↗" }
                }
            }
        }
    }
}
