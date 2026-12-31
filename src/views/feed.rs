//! Lists of posts and comments: feeds, saves and the reader's own.
use super::comment::listed_comment;
use super::format::{compact_count, local_day, safe_color, score, short_number};
use super::layout::{Here, Tab, script, subscription_script};
use super::parts::{community_color, join_button, menu_time, online, points, save_button};
use super::post::Posts;
use super::{Page, icons};
use crate::js::{Json, show, show_number};
use crate::utils::is_community_name;
use crate::utils::reddit_listing::{FeedQuery, Listing};
use maud::{Html, html};
use serde_json::Value;

/// A community's feed, several communities' or the home page's.
pub struct Feed<'a> {
    /// The community, or several joined with "+".
    pub subreddit: &'a str,
    pub is_home: bool,
    /// Whether the feed has a hard age cap.
    pub recent_only: bool,
    pub listing: &'a Listing,
    /// The community's about.json record, or null.
    pub about: &'a Value,
    pub query: &'a FeedQuery,
    pub is_subscribed: bool,
    pub subscribed: &'a [String],
    pub current_url: &'a str,
}

/// Sizes the rank and score columns for the page's widest numbers.
fn column_widths<'a>(last_rank: usize, posts: impl Iterator<Item = &'a Value>) -> String {
    let digits = last_rank.to_string().len();
    let widest = posts.map(|post| score(points(post)).len()).max().unwrap_or(0).max(3);
    format!("--rank-digits:{digits};--score-chars:{widest}")
}

fn next_page(href: &str, with_label: bool) -> Html {
    html! {
        div.footer {
            div.footer-item {
                @if with_label { span.d-only { "view more:" } }
                a href=(href) {
                    span.m-only { "next ⟶" }
                    span.d-only { "next ›" }
                }
            }
        }
    }
}

pub(super) fn next_link(href: &str) -> Html {
    next_page(href, true)
}

impl Feed<'_> {
    fn is_multi(&self) -> bool {
        self.is_home || self.subreddit.contains('+')
    }

    fn base_url(&self) -> String {
        if self.is_home { String::new() } else { format!("/r/{}", self.subreddit) }
    }

    fn rank_start(&self) -> usize {
        usize::try_from(self.query.count).unwrap_or(0)
    }

    fn is_broad(&self) -> bool {
        matches!(self.subreddit.to_lowercase().as_str(), "all" | "popular")
    }

    /// The community's record, when the page shows one community's own header.
    fn community(&self) -> Option<&Value> {
        (!self.is_multi() && !self.is_broad() && self.about.is("display_name")).then_some(self.about)
    }

    fn community_name(&self) -> &str {
        self.about.text("display_name").unwrap_or(self.subreddit)
    }

    fn posts<'p>(&'p self, page: &'p Page) -> Posts<'p> {
        Posts { page, subreddit: Some(self.subreddit), subscribed: self.subscribed, current_url: self.current_url }
    }

    fn list(&self, page: &Page) -> Html {
        let posts = self.posts(page);
        html! {
            @for (index, post) in self.listing.items.iter().enumerate() {
                (posts.post(post.at("data"), Some(self.rank_start() + index + 1)))
            }
            @if self.listing.items.is_empty() {
                p.search-message {
                    @if self.recent_only { "No posts from the " (menu_time(&self.query.t)) " on this page." }
                    @else { "No posts found on this page." }
                }
            }
        }
    }

    fn next_href(&self, after: &str) -> String {
        let mut query = self.query.params();
        query.set("after", after);
        query.set("count", (self.rank_start() + self.listing.items.len()).to_string());
        format!("{}?{}", if self.is_home { "/".into() } else { self.base_url() }, query.encode())
    }

    /// The posts alone, which infinite scroll adds to the page it's on.
    pub fn fragment(&self, page: &Page) -> Html {
        html! {
            (self.list(page))
            @if let (true, Some(after)) = (self.listing.items.is_empty(), &self.listing.after) {
                (next_page(&self.next_href(after), false))
            }
        }
    }

    pub fn page(&self, page: &Page) -> Html {
        let view = page.view();
        let base = self.base_url();
        let sort = page.sort();
        let query = self.query;
        // Desktop header: old reddit's page name, sort tabs, and RES's image
        // toggle.
        let mut tabs: Vec<Tab> = ["hot", "new", "rising", "controversial", "top"]
            .map(|label| Tab { label, href: format!("{base}?sort={label}&view={view}"), selected: query.sort == label })
            .into();
        let (label, other) = if page.is_card() { ("hide images", "compact") } else { ("show images", "card") };
        tabs.push(Tab { label, href: format!("{base}?sort={sort}&view={other}"), selected: false });
        let here = Here {
            name: if self.is_home { "" } else { self.community_name() },
            href: format!("{base}?view={view}"),
            current: if self.is_home { "home".into() } else { self.subreddit.to_lowercase() },
            subreddit: (!self.is_multi()).then_some(self.subreddit),
            tabs,
        };
        let posts = &self.listing.items;
        let widths = column_widths(self.rank_start() + posts.len(), posts.iter().map(|post| post.at("data")));
        // Infinite scroll needs a post to continue from.
        let after = self.listing.after.as_deref().filter(|after| !after.is_empty());
        let scrolls = page.infinite_scroll() && !posts.is_empty();
        let search_in = (!self.is_multi() && !self.is_broad()).then(|| self.community_name());
        let body = html! {
            body.home-page[self.is_home] data-theme=[page.user_theme()] {
                main #content {
                    (page.header(&here))
                    div.page-content {
                        (self.hero(page, &base, &sort))
                        @if let Some(about) = self.community() { (self.about(about)) }
                        @if matches!(query.sort.as_str(), "top" | "controversial") {
                            (self.time_menu(&base, view))
                        }
                        div #posts-container style=(widths) { (self.list(page)) }
                        @if let Some(after) = after {
                            @if scrolls {
                                div.page-divider { "─────" }
                                div #infinite-scroll-sentinel data-after=(after) data-subreddit=(if self.is_home { "home" } else { self.subreddit }) data-sort=(query.sort) data-t=(query.t) data-view=(query.view) data-count=(self.rank_start()) data-expires-at=[self.listing.expires_at.map(show_number)] data-current-url=(self.current_url) {}
                                div #loading-indicator { "Loading more posts..." }
                            } @else {
                                (next_link(&self.next_href(after)))
                            }
                        }
                    }
                    aside.side.d-only {
                        (page.search_box(search_in))
                        @if let Some(about) = self.community() {
                            (page.titlebox(about, self.subreddit, self.is_subscribed, about.text("description_html")))
                        } @else {
                            a.morelink href={ "/subs?view=" (view) } { "Manage subscriptions" }
                            a.morelink href={ "/search?view=" (view) } { "Find communities" }
                        }
                    }
                    // After the sidebar, so the desktop columns have their final
                    // widths when the script measures where a returning reader left
                    // off.
                    @if scrolls && after.is_some() {
                        script {
                            (Html::from_already_escaped(include_str!("scripts/infinite-scroll.js").replace("__CAN_WRITE__", if page.can_write { "true" } else { "false" })))
                        }
                    }
                }
            }
        };
        page.document("home", subscription_script(), body)
    }

    /// The feed's title and controls. Phones get the community's banner; desktop
    /// keeps the plain title.
    fn hero(&self, page: &Page, base: &str, sort: &str) -> Html {
        let view = page.view();
        let name = self.community_name();
        let community = self.community();
        let about = (!self.is_multi() && self.about.is_object()).then_some(self.about);
        let query = self.query;
        let mut sort_label = query.sort.clone();
        if matches!(query.sort.as_str(), "top" | "controversial") {
            sort_label.push_str(&format!(" {}", query.t));
        }
        let thousands = |count: &Value| compact_count(count).replace('K', "k");
        let sort_choice = |label: &str, query: &str| {
            html! { div { a href={ (base) "?sort=" (query) "&view=" (view) } { (label) } } }
        };
        html! {
            @if community.is_some() {
                input #m-tab-feed.m-tab-input.m-only type="radio" name="m-community-tab" checked;
                input #m-tab-about.m-tab-input.m-only type="radio" name="m-community-tab";
            }
            div.hero.feed-hero {
                @if let Some(about) = community {
                    div.m-banner.m-only style=(self.banner(page, about)) {}
                    div.m-community.m-only {
                        span.m-community-avatar.m-community-avatar-lg aria-hidden="true" {
                            @if let Some(icon) = page.community_icon(about) {
                                img src=(icon) alt="";
                            } @else {
                                span.m-community-fallback style={ "background-color:" (community_color(about)) } { "r/" }
                            }
                        }
                        div.m-community-text {
                            div.m-community-name { "r/" (name) }
                            div.m-community-stats {
                                (thousands(about.at("subscribers"))) " members"
                                @if let Some(online) = online(about) { " and " (thousands(online)) " online" }
                            }
                        }
                    }
                    div.m-community-actions.m-only { (join_button(self.subreddit, self.is_subscribed, false)) }
                } @else if !self.is_home {
                    div.m-feed-title.m-only { "r/" (name) }
                }
                @if self.is_home {
                    form.m-home-search.m-only action="/post-search" method="get" role="search" {
                        span.m-home-search-mark aria-hidden="true" { "L" }
                        input type="search" name="q" placeholder="Find anything" aria-label="Search posts" autocomplete="off";
                        input type="hidden" name="view" value=(view);
                    }
                }
                div.sub-title {
                    h1 {
                        @if self.is_multi() {
                            a href={ "/?sort=" (sort) "&view=" (view) } { "home" }
                        } @else {
                            a href={ "/r/" (self.subreddit) "?sort=" (sort) "&view=" (view) } { "r/" (self.subreddit) }
                        }
                    }
                    @if !self.is_multi() {
                        div #button-container { (toggle_button(self.subreddit, self.is_subscribed)) }
                    }
                }
                @if let Some(about) = about {
                    div.about { (show(about.at("public_description"))) }
                    div.info-container {
                        p {
                            (short_number(about.at("accounts_active"))) " active \u{a0}·\u{a0} "
                            (short_number(about.at("subscribers"))) " subscribers"
                        }
                    }
                }
                div.feed-controls {
                    @if community.is_some() {
                        div.m-tabs.m-only role="tablist" {
                            label.m-tab.m-tab-feed for="m-tab-feed" { "Feed" }
                            label.m-tab.m-tab-about for="m-tab-about" { "About" }
                        }
                    }
                    details.sort-details {
                        summary.sorting aria-label={ "Sort: " (sort_label) } {
                            (sort_label)
                            span.d-only { " ▾" }
                            span.m-chevron.m-only { (icons::CHEVRON_DOWN) }
                        }
                        div.sort-opts {
                            @for sort in ["hot", "new", "rising", "controversial", "top"] { (sort_choice(sort, sort)) }
                            (sort_choice("top day", "top&t=day"))
                            (sort_choice("top week", "top&t=week"))
                            @if !self.recent_only {
                                (sort_choice("top month", "top&t=month"))
                                (sort_choice("top year", "top&t=year"))
                                (sort_choice("top all", "top&t=all"))
                            }
                        }
                    }
                    details.view-details {
                        summary.viewing aria-label={ "View: " (view) } {
                            span.d-only { (view) " ▾" }
                            span.m-chevron.m-only { (icons::CHEVRON_DOWN) }
                        }
                        div.view-opts {
                            @for view in ["compact", "card"] {
                                div { a href={ (base) "?sort=" (sort) "&view=" (view) } { (view) } }
                            }
                        }
                    }
                }
            }
        }
    }

    fn banner(&self, page: &Page, about: &Value) -> String {
        let image = ["mobile_banner_image", "banner_background_image", "banner_img"]
            .into_iter()
            .find_map(|name| page.safe_image_url(about.at(name)));
        if let Some(image) = image {
            return format!("background-image:url(\"{image}\")");
        }
        let color = ["banner_background_color", "primary_color", "key_color"]
            .into_iter()
            .find_map(|name| safe_color(about.at(name)));
        format!("background-color:{}", color.unwrap_or("#33464c"))
    }

    fn about(&self, about: &Value) -> Html {
        let name = self.community_name();
        html! {
            section.m-about.m-only aria-label={ "About r/" (name) } {
                h2.m-about-title { "r/" (name) }
                @if let Some(description) = about.text("public_description") {
                    p.m-about-description { (description) }
                }
                dl.m-about-stats {
                    div {
                        dt { (compact_count(about.at("subscribers"))) }
                        dd { "Members" }
                    }
                    @if let Some(online) = online(about) {
                        div {
                            dt { (compact_count(online)) }
                            dd { "Online" }
                        }
                    }
                }
                @if about.is("created_utc") {
                    p.m-about-created { "Created " (local_day(about.at("created_utc"))) }
                }
            }
        }
    }

    /// old reddit's "links from" menu.
    fn time_menu(&self, base: &str, view: &str) -> Html {
        let times: &[&str] =
            if self.recent_only { &["hour", "day", "week"] } else { &["hour", "day", "week", "month", "year", "all"] };
        let query = self.query;
        html! {
            div.menuarea.d-only {
                span.dropdown-title { "links from:" }
                details.dropdown.lightdrop {
                    summary { (menu_time(&query.t)) }
                    div.drop-choices {
                        @for time in times {
                            a.choice.selected[*time == query.t] href={ (base) "?sort=" (query.sort) "&t=" (time) "&view=" (view) } { (menu_time(time)) }
                        }
                    }
                }
            }
        }
    }
}

/// The plain subscribe button, which subscriptions.js wires up.
pub(super) fn toggle_button(subreddit: &str, is_subscribed: bool) -> Html {
    debug_assert!(subreddit.is_empty() || is_community_name(subreddit));
    html! {
        button onclick={ "toggleSub('" (subreddit) "')" } id={ "thinger_" (subreddit) } {
            @if is_subscribed { "unsubscribe" } @else { "subscribe" }
        }
    }
}

/// What a page shows when Reddit doesn't answer.
pub struct FeedError<'a> {
    pub title: &'a str,
    /// What couldn't load, as "these comments".
    pub subject: &'a str,
    /// Whether the reader has no way to sign in to Reddit.
    pub missing_auth: bool,
    pub retry_url: &'a str,
    pub reddit_url: Option<&'a str>,
}

impl FeedError<'_> {
    pub fn fragment(&self) -> Html {
        html! {
            section.feed-error role="status" aria-labelledby="feed-error-title" {
                h1 #feed-error-title { (self.title) }
                @if self.missing_auth {
                    p {
                        "Reddit couldn't load " (self.subject) ", and no Reddit authentication is available for your account. "
                        "Add a cookie or bearer token from a signed-in burner account in Settings, then try again."
                    }
                    a.feed-error-settings href="/dashboard#reddit-authentication" { "Add Reddit authentication" }
                } @else {
                    p {
                        "Reddit couldn't load " (self.subject) ". Try again in a moment. "
                        "If the problem continues, check your Reddit authentication in Settings."
                    }
                    a.feed-error-settings href="/dashboard#reddit-authentication" { "Check Reddit authentication" }
                }
                a href=(self.retry_url) { "Try again" }
                @if let Some(url) = self.reddit_url { a href=(url) { "View on Reddit" } }
            }
        }
    }

    pub fn page(&self, page: &Page) -> Html {
        page.layout(&self.title.to_lowercase(), &Here::default(), html! { div.hero { (self.fragment()) } })
    }
}

/// The posts or comments of the Reddit account the reader writes as, newest
/// first, which the header's karma links.
pub struct History<'a> {
    pub account: &'a str,
    /// Whether these are the account's comments, not its posts.
    pub comments: bool,
    pub items: &'a [Value],
    pub after: Option<&'a str>,
    /// How many came before this page.
    pub count: usize,
    pub subscribed: &'a [String],
    pub current_url: &'a str,
}

impl History<'_> {
    pub fn page(&self, page: &Page) -> Html {
        let view = page.view();
        let href = |listing: &str| format!("/user/{}/{listing}?view={view}", self.account);
        let listing = if self.comments { "comments" } else { "submitted" };
        let tabs = ["comments", "submitted"].map(|label| Tab { label, href: href(label), selected: label == listing });
        let here = Here { tabs: tabs.into(), ..Here::named(self.account, href(listing)) };
        let last = self.count + self.items.len();
        let posts = self.items.iter().filter(|item| item.at("kind") == "t3").map(|item| item.at("data"));
        let feed = Posts { page, subreddit: None, subscribed: self.subscribed, current_url: self.current_url };
        let content = html! {
            div.page-content {
                div.hero.feed-hero {
                    div.m-feed-title.m-only { @if self.comments { "Your comments" } @else { "Your posts" } }
                }
                div #posts-container style=(column_widths(last, posts)) {
                    @for (index, item) in self.items.iter().enumerate() {
                        @if item.at("kind") == "t1" {
                            (listed_comment(page, Some(self.account), item.at("data")))
                        } @else {
                            (feed.post(item.at("data"), Some(self.count + index + 1)))
                        }
                    }
                    @if self.items.is_empty() {
                        p.search-message {
                            @if self.count > 0 { "Nothing more." }
                            @else { "No " (if self.comments { "comments" } else { "posts" }) " yet." }
                        }
                    }
                }
                @if let Some(after) = self.after {
                    (next_link(&format!("{}&after={after}&count={last}", href(listing))))
                }
            }
        };
        let title = format!("{} by {}", if self.comments { "comments" } else { "posts" }, self.account);
        page.layout(&title, &here, content)
    }
}

/// Something the reader saved.
pub struct Saved {
    /// Its fullname.
    pub name: String,
    /// None when Reddit no longer returns it: deleted outright, or in a
    /// community that went private.
    pub thing: Option<Value>,
}

impl Saved {
    fn id(&self) -> &str {
        &self.name[3..]
    }

    fn is_comment(&self) -> bool {
        self.name.starts_with("t1_")
    }
}

pub struct SavedPage<'a> {
    pub saves: &'a [Saved],
    /// The last save's row, when more follow.
    pub after: Option<i64>,
    pub count: usize,
    pub subscribed: &'a [String],
    pub current_url: &'a str,
}

impl SavedPage<'_> {
    pub fn page(&self, page: &Page) -> Html {
        let view = page.view();
        let (label, other) = if page.is_card() { ("hide images", "compact") } else { ("show images", "card") };
        let tab = Tab { label, href: format!("/saved?view={other}"), selected: false };
        let here = Here { tabs: vec![tab], ..Here::named("saved", format!("/saved?view={view}")) };
        let last = self.count + self.saves.len();
        let posts = self.saves.iter().filter(|save| !save.is_comment()).filter_map(|save| save.thing.as_ref());
        let feed = Posts { page, subreddit: None, subscribed: self.subscribed, current_url: self.current_url };
        let content = html! {
            div.page-content {
                div.hero.feed-hero { div.m-feed-title.m-only { "Saved" } }
                div #posts-container style=(column_widths(last, posts)) {
                    @for (index, save) in self.saves.iter().enumerate() {
                        @match &save.thing {
                            Some(comment) if save.is_comment() => (listed_comment(page, None, comment)),
                            Some(post) => (feed.post(post, Some(self.count + index + 1))),
                            None => (unavailable(save, view)),
                        }
                    }
                    @if self.saves.is_empty() {
                        p.search-message {
                            @if self.count > 0 { "Nothing more saved." }
                            @else { "Nothing saved yet. Save a post or comment and it shows up here." }
                        }
                    }
                }
                @if let Some(after) = self.after {
                    (next_link(&format!("/saved?view={view}&after={after}&count={last}")))
                }
            }
        };
        page.layout("saved", &here, content)
    }
}

fn unavailable(save: &Saved, view: &str) -> Html {
    html! {
        article.post.saved-unavailable {
            p.search-message {
                "Reddit no longer returns this saved " (if save.is_comment() { "comment" } else { "post" }) ". "
                @if !save.is_comment() {
                    a href={ "/comments/" (save.id()) "?view=" (view) } { "open it" }
                    " or "
                }
                (save_button(&save.name, true))
            }
        }
    }
}

impl Page {
    /// The reader's subscriptions, with the tools to change them. `can_sync`
    /// says whether they saved a credential that signs in to Reddit.
    pub fn subscriptions_page(&self, can_sync: bool) -> Html {
        let here = Here::named("subscriptions", "/subs").current("subs");
        let names = &self.subscriptions;
        let content = html! {
            div.hero {
                div.subs-header {
                    h1 { "subscriptions" }
                    div.subs-actions {
                        button.add-bulk-btn type="button" onclick="toggleBulkAdd()" aria-controls="bulk-add-container" aria-expanded="false" { "Bulk add" }
                        @if can_sync {
                            button #sync-btn.add-bulk-btn type="button" onclick="toggleSync()" aria-controls="sync-container" aria-expanded="false" { "Sync from Reddit" }
                        }
                    }
                }
                div #bulk-add-container style="display: none;" {
                    p.bulk-add-label { "Paste subreddit names (one per line or comma-separated):" }
                    textarea #bulk-input placeholder="programming, webdev, technology..." {}
                    div #bulk-tags-container {}
                    div.bulk-actions {
                        button #bulk-add-btn onclick="processBulkAdd()" { "Add Subscriptions" }
                        button #bulk-clear-btn onclick="clearBulkAdd()" { "Clear" }
                    }
                    div #bulk-feedback {}
                }
                @if can_sync {
                    div #sync-container hidden {
                        p #sync-message role="status" {}
                        div #sync-choices hidden {
                            p #sync-missing.sync-names {}
                            p #sync-extra.sync-names {}
                            div.bulk-actions {
                                button #sync-add type="button" onclick="applySync(false)" {}
                                button #sync-replace.danger-btn type="button" onclick="applySync(true)" {}
                            }
                        }
                    }
                }
                @if !names.is_empty() {
                    div.subs-controls {
                        input #subs-filter type="text" placeholder="Filter subscriptions..." aria-label="Filter subscriptions" oninput="filterSubs()";
                    }
                }
                div #subs-list {
                    @if names.is_empty() {
                        p.empty-state { "No subscriptions yet." a href="/sub-search" { "Search for subreddits" } }
                    } @else {
                        p {
                            @for name in names {
                                div.sub-title data-subreddit=(name) {
                                    (super::parts::initial_avatar(name))
                                    h4 { a href={ "/r/" (name) "?sort=" (self.sort()) "&view=" (self.view()) } { "r/" (name) } }
                                    div #button-container.d-only { (toggle_button(name, true)) }
                                    // Phones get the community page's Joined
                                    // toggle; leaving one by mistake is a tap
                                    // away from undoing.
                                    span.m-only { (join_button(name, true, true)) }
                                }
                            }
                        }
                    }
                }
                // Below the list, away from the filter, since it can't be
                // undone.
                @if !names.is_empty() {
                    div.subs-danger {
                        button.danger-btn type="button" onclick="confirmUnsubscribeAll()" { "Unsubscribe All" }
                    }
                }
            }
        };
        self.layout_with("subscriptions", subscription_script(), &here, content)
    }

    /// One picture or video, as large as the window.
    pub fn media_page(&self, url: &str) -> Html {
        let extension = url.rsplit('.').next().unwrap_or("").to_lowercase();
        let source = self.media_url(url);
        let body = html! {
            body.media-maximized {
                div.media-maximized.container {
                    @if matches!(extension.as_str(), "jpg" | "jpeg" | "png" | "gif" | "webp") {
                        img.media-maximized src=(source) onclick="toggleZoom(event)";
                    } @else {
                        video.media-maximized src=(source) controls {}
                    }
                }
            }
        };
        self.document("home", script(include_str!("scripts/media.js")), body)
    }

    /// What the service worker shows without a connection.
    pub fn offline_page(&self) -> Html {
        let content = html! {
            div.hero {
                div.offline-container {
                    h1 { "You're Offline" }
                    p.offline-message {
                        "It looks like you've lost your internet connection." br; "Check your connection and try again."
                    }
                    div.offline-actions {
                        button onclick="window.location.reload()" { "Retry" }
                        a href="/" { "Go Home" }
                    }
                    div.offline-info {
                        p { "Some features may still work:" }
                        ul {
                            li { "Previously viewed pages (if cached)" }
                            li { "Your subscriptions list" }
                            li { "Settings and preferences" }
                        }
                    }
                }
            }
        };
        self.layout("offline", &Here::named("offline", "/offline"), content)
    }

    /// An edited post's or comment's new text, for edits.js to show in place.
    pub fn edited_text(&self, html: &str) -> String {
        self.reddit_html(html)
    }
}
