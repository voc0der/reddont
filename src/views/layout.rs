//! What surrounds every page: the document's head and the site header.
use super::parts::initial_avatar;
use super::{Page, icons};
use crate::js::group_digits;
use crate::utils::is_community_name;
use maud::{DOCTYPE, Html, html};

/// The current page, as the header shows it.
#[derive(Default)]
pub struct Here<'a> {
    /// old reddit's page name, and where it links.
    pub name: &'a str,
    pub href: String,
    /// The matching link in the subreddit bar and the phone drawer.
    pub current: String,
    /// Set on a single community's pages, which count as a visit in the "my
    /// subreddits" list and the drawer's Recent.
    pub subreddit: Option<&'a str>,
    /// old reddit's tab menu.
    pub tabs: Vec<Tab>,
}

pub struct Tab {
    pub label: &'static str,
    pub href: String,
    pub selected: bool,
}

impl<'a> Here<'a> {
    pub fn named(name: &'a str, href: impl Into<String>) -> Self {
        Here { name, href: href.into(), ..Here::default() }
    }

    pub fn current(self, current: &str) -> Self {
        Here { current: current.into(), ..self }
    }
}

/// Past about a phone screen of subscriptions, the drawer adds a filter and the
/// most recently visited ones.
const LONG_LIST: usize = 10;

pub fn script(source: &'static str) -> Html {
    html! { script { (Html::from_already_escaped_const(source)) } }
}

/// The scripts of pages that change subscriptions.
pub fn subscription_script() -> Html {
    html! { script defer { (Html::from_already_escaped_const(include_str!("scripts/subscriptions.js"))) } }
}

fn karma(points: Option<i64>) -> String {
    points.map_or("?".into(), |points| group_digits(points as f64))
}

impl Page {
    fn head(&self, title: &str) -> Html {
        let asset = |url: &str| self.assets.asset_url(url);
        html! {
            head {
                meta name="viewport" content="width=device-width, initial-scale=1.0, viewport-fit=cover";
                meta charset="UTF-8";
                meta name="csrf-token" content=(self.csrf);
                title { (title) " · reddont " }

                // Icons. Their sources and the other logo versions are in
                // branding/. sizes="32x32" rather than "any" lets Chrome pick
                // the SVG.
                link rel="icon" href="/favicon.ico" sizes="32x32";
                link rel="icon" href="/favicon.svg" type="image/svg+xml";

                // The installed app. public/manifest.json uses the same theme
                // color.
                link rel="manifest" href="/manifest.json";
                meta name="theme-color" content="#0e1113";
                meta name="color-scheme" content="light dark";
                meta name="mobile-web-app-capable" content="yes";
                meta name="application-name" content="Reddont";
                meta name="apple-mobile-web-app-capable" content="yes";
                meta name="apple-mobile-web-app-status-bar-style" content="black-translucent";
                meta name="apple-mobile-web-app-title" content="Reddont";
                link rel="apple-touch-icon" href="/apple-touch-icon.png";
                (script(include_str!("scripts/service-worker.js")))

                link rel="stylesheet" href=(asset("/styles.css"));
                // Phones get reddit's mobile web layout, set in the system font
                // like reddit.
                link rel="stylesheet" href=(asset("/mobile.css")) media="(max-width: 767px)";
                // Everything wider gets old reddit as Reddit Enhancement Suite
                // shows it. The query is the exact complement of mobile.css's,
                // so no width (fractional zoom included) falls between the two.
                link rel="stylesheet" href=(asset("/desktop.css")) media="not all and (max-width: 767px)";
                @if let Some(theme) = &self.theme {
                    link rel="stylesheet" href=(asset(&format!("/{theme}.css")));
                }
                script src=(asset("/comments.js")) defer {}
                @if self.can_write {
                    script src=(asset("/votes.js")) defer {}
                    script src=(asset("/replies.js")) defer {}
                    script src=(asset("/edits.js")) defer {}
                }
                // dash.js is bigger than the rest of a page put together, so
                // only pages with a hosted video load it, once everything else
                // has.
                meta name="dash-player" content=(asset("/vendor/dash.all.min.js"));
                (script(include_str!("scripts/page.js")))
            }
        }
    }

    /// A whole document. `scripts` go between the head and the body.
    pub(super) fn document(&self, title: &str, scripts: Html, body: Html) -> Html {
        html! {
            (DOCTYPE)
            html {
                (self.head(title))
                (scripts)
                (body)
            }
        }
    }

    /// A page under the site header.
    pub(super) fn layout(&self, title: &str, here: &Here, content: Html) -> Html {
        self.layout_with(title, html! {}, here, content)
    }

    pub(super) fn layout_with(&self, title: &str, scripts: Html, here: &Here, content: Html) -> Html {
        let body = html! {
            body data-theme=[self.user_theme()] {
                main #content {
                    (self.header(here))
                    (content)
                }
            }
        };
        self.document(title, scripts, body)
    }

    pub(super) fn csrf_field(&self) -> Html {
        html! { input type="hidden" name="_csrf" value=(self.csrf); }
    }

    pub(super) fn header(&self, here: &Here) -> Html {
        let view = format!("view={}", self.view());
        let signed_in = self.user.is_some();
        let username = self.user.as_ref().map_or("", |user| &user.username);
        let community = here
            .subreddit
            .filter(|name| is_community_name(name) && !matches!(name.to_lowercase().as_str(), "all" | "popular"));
        let submit = community.map_or("/reddit/submit".into(), |name| format!("/reddit/submit?sr={name}"));
        // Writing, the header shows the account's post and comment karma, as
        // old reddit's does, each linking that account's posts or comments.
        // It's absent while Reddit doesn't answer.
        let account = self.account.as_ref().filter(|_| signed_in && self.can_write);
        let listing = |kind: &str| account.map(|account| format!("/user/{}/{kind}?{view}", account.name));
        let (posts, comments) = (listing("submitted"), listing("comments"));
        html! {
            header.header {
                @if signed_in { (self.subreddit_bar(here, &view)) }
                (self.drawer(here, &view, signed_in))
                a.brand href={ "/?" (view) } aria-label="Reddont home" {
                    img.brand-mark src="/favicon.svg" alt="" width="32" height="32";
                    span.brand-name { "reddont" }
                }
                @if !here.name.is_empty() {
                    span.pagename.d-only { a href=(here.href) { (here.name) } }
                }
                @if !here.tabs.is_empty() {
                    ul.tabmenu.d-only {
                        @for tab in &here.tabs {
                            li.selected[tab.selected] { a href=(tab.href) { (tab.label) } }
                        }
                    }
                }
                div.header-item.account-nav {
                    @if signed_in {
                        a.account-link href={ "/dashboard?" (view) } { (username) }
                        @if let Some(account) = account {
                            span.userkarma.d-only {
                                "("
                                a href=[&posts] title={ "u/" (account.name) "'s post karma" } { (karma(account.post_karma)) }
                                "·"
                                a href=[&comments] title={ "u/" (account.name) "'s comment karma" } { (karma(account.comment_karma)) }
                                ")"
                            }
                        }
                        @if self.can_write {
                            span.separator.d-only aria-hidden="true" { "|" }
                            a.d-only href=(submit) { "create post" }
                        }
                        @if self.can_save() {
                            span.separator.d-only aria-hidden="true" { "|" }
                            a.d-only href={ "/saved?" (view) } { "saved" }
                        }
                        span.separator.d-only aria-hidden="true" { "|" }
                        a.d-only href={ "/dashboard?" (view) } { "preferences" }
                        span.separator.d-only aria-hidden="true" { "|" }
                        a.logout-link href="/logout" { "logout" }
                    } @else {
                        a href="/login" { "login" }
                    }
                }
                div.m-header-actions.m-only {
                    @if self.can_write {
                        a.m-icon-btn href=(submit) aria-label="Create post" { (icons::PLUS_CIRCLE) }
                    }
                    a.m-icon-btn href={ "/search?" (view) } aria-label="Search" { (icons::SEARCH) }
                    details.m-overflow.m-header-menu {
                        summary.m-icon-btn aria-label="Account menu" { (icons::OVERFLOW) }
                        div.m-menu {
                            @if signed_in {
                                a.m-menu-item href={ "/dashboard?" (view) } { (icons::USER) span { (username) } }
                                @if let Some(account) = account {
                                    a.m-menu-item href=[&posts] {
                                        (icons::VIEW_COMPACT)
                                        span { "Your posts" }
                                        span.m-menu-count title="post karma" { (karma(account.post_karma)) }
                                    }
                                    a.m-menu-item href=[&comments] {
                                        (icons::COMMENT)
                                        span { "Your comments" }
                                        span.m-menu-count title="comment karma" { (karma(account.comment_karma)) }
                                    }
                                }
                                @if self.can_save() {
                                    a.m-menu-item href={ "/saved?" (view) } { (icons::SAVE) span { "Saved" } }
                                }
                                a.m-menu-item href={ "/subs?" (view) } { (icons::COMMUNITIES) span { "Subscriptions" } }
                                a.m-menu-item href="/logout" { (icons::LOGOUT) span { "Log out" } }
                            } @else {
                                a.m-menu-item href="/login" { (icons::USER) span { "Log in" } }
                            }
                        }
                    }
                }
            }
        }
    }

    /// The desktop bar of links to subreddits, with RES's subreddit list.
    /// page.js wires up the list's filter, sorting and visit times.
    fn subreddit_bar(&self, here: &Here, view: &str) -> Html {
        let links =
            [("home", "/"), ("popular", "/r/popular"), ("all", "/r/all"), ("subs", "/subs"), ("search", "/search")];
        html! {
            div #sr-header-area.d-only data-subreddit=[here.subreddit] {
                details.dropdown.sr-dropdown {
                    summary { "my subreddits" }
                    div.drop-choices.sr-list {
                        div.sr-list-head {
                            input.sr-list-filter type="search" placeholder="Filter subreddits..." aria-label="Filter subreddits" autocomplete="off" spellcheck="false";
                            a.sr-list-all href={ "/subs?" (view) } { "View all »" }
                        }
                        table.sr-list-table {
                            thead {
                                tr {
                                    th aria-sort="ascending" { button type="button" data-sort="name" { "subreddit" } }
                                    th { button type="button" data-sort="visited" { "last visited" } }
                                }
                            }
                            tbody {
                                @for name in &self.subscriptions {
                                    tr data-sub=(name.to_lowercase()) {
                                        td { a href={ "/r/" (name) "?" (view) } { (name) } }
                                        td.sr-visited { "N/A" }
                                    }
                                }
                                @if self.subscriptions.is_empty() {
                                    tr { td.sr-list-empty colspan="2" { "no subscriptions yet" } }
                                }
                            }
                        }
                    }
                }
                ul.sr-bar {
                    @for (label, href) in links {
                        li { a.selected[here.current == label] href={ (href) "?" (view) } { (label) } }
                    }
                }
                @if !self.subscriptions.is_empty() {
                    ul.sr-bar.sr-bar-subs {
                        @for name in &self.subscriptions {
                            li {
                                a.selected[here.current == name.to_lowercase()] href={ "/r/" (name) "?" (view) } { (name) }
                            }
                        }
                    }
                }
                a #sr-more-link href={ "/subs?" (view) } { "edit »" }
            }
        }
    }

    /// The phone drawer is for getting around: the feeds, then each
    /// subscription. Search sits in the header, and the account links in its ⋯
    /// menu. Edit opens /subs to manage the list.
    fn drawer(&self, here: &Here, view: &str, signed_in: bool) -> Html {
        let feeds = [
            ("home", "Home", "/", icons::HOME),
            ("popular", "Popular", "/r/popular", icons::POPULAR),
            ("all", "All", "/r/all", icons::ALL),
        ];
        let is_long = self.subscriptions.len() > LONG_LIST;
        let current = |name: &str| (here.current == name).then_some("page");
        html! {
            details.m-drawer.m-only {
                summary.m-icon-btn aria-label="Open navigation" { (icons::MENU) }
                div.m-drawer-scrim onclick="this.closest('details').open = false" {}
                nav.m-drawer-panel aria-label="Navigation" {
                    @for (name, label, href, icon) in feeds {
                        a.m-drawer-item href={ (href) "?" (view) } aria-current=[current(name)] { (icon) span { (label) } }
                    }
                    @if signed_in {
                        hr.m-drawer-rule;
                        // On a long list, page.js fills Recent from this
                        // browser's visit times and shows the filter.
                        @if is_long {
                            section.m-drawer-section.m-drawer-recent hidden aria-labelledby="m-drawer-recent-title" {
                                h2 #m-drawer-recent-title.m-drawer-heading { "Recent" }
                                div.m-drawer-recent-list {}
                            }
                        }
                        section.m-drawer-section.m-drawer-subs aria-labelledby="m-drawer-subs-title" {
                            div.m-drawer-section-head {
                                h2 #m-drawer-subs-title.m-drawer-heading { "Subscriptions" }
                                a.m-drawer-edit href={ "/subs?" (view) } aria-label="Edit subscriptions" { "Edit" }
                            }
                            @if is_long {
                                input.m-drawer-filter type="search" placeholder="Filter subscriptions" aria-label="Filter subscriptions" autocomplete="off" spellcheck="false" enterkeyhint="go" hidden;
                            }
                            @for name in &self.subscriptions {
                                a.m-drawer-item.m-drawer-sub href={ "/r/" (name) "?" (view) } data-sub=(name.to_lowercase()) aria-current=[current(&name.to_lowercase())] {
                                    (initial_avatar(name))
                                    span.m-drawer-sub-name { "r/" (name) }
                                }
                            }
                            @if self.subscriptions.is_empty() {
                                p.m-drawer-empty { "No subscriptions yet." }
                                a.m-drawer-item href={ "/sub-search?" (view) } { (icons::SEARCH) span { "Find communities" } }
                            }
                        }
                    }
                }
            }
        }
    }
}
