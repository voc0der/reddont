//! Searching for posts and communities.
use super::Page;
use super::feed::{next_link, toggle_button};
use super::format::{age, whole_number};
use super::layout::{Here, subscription_script};
use super::parts::{search_menus, search_options, subscribe_button};
use super::post::Posts;
use crate::js::{Json, encode_component, show};
use crate::utils::reddit_search::{Search, search_href};
use maud::{Html, html};
use serde_json::Value;

const FILTERS: [(&str, &str, &str); 7] = [
    ("subreddit", "ohio", "find submissions in 'r/ohio'"),
    ("author", "spez", "find submissions by 'u/spez'"),
    ("site", "x.com", "find submissions from 'x.com'"),
    ("url", "text", "search for 'text' in url"),
    ("selftext", "text", "search for 'text' in post contents"),
    ("self", "yes/no", "include/exclude selftext posts"),
    ("nsfw", "yes/no", "include/exclude over-18 posts"),
];

/// What a search for posts found.
pub struct PostSearch<'a> {
    pub search: &'a Search,
    pub items: &'a [Value],
    pub after: Option<&'a str>,
    /// Matching subreddits, which old reddit lists above a site-wide search.
    pub communities: &'a [Value],
    pub message: Option<&'a str>,
    pub subscribed: &'a [String],
    pub current_url: &'a str,
}

fn here() -> Here<'static> {
    Here::named("search", "/search").current("search")
}

impl Page {
    fn community_search_form(&self, query: &str) -> Html {
        html! {
            form.search-bar action="/sub-search" method="get" {
                input.search-input type="text" name="q" placeholder="type in a search term..." value=(query) required;
                input type="hidden" name="sort" value=(self.sort());
                input type="hidden" name="view" value=(self.view());
                button.search-button type="submit" { "go" }
            }
        }
    }

    fn post_search_form(&self, search: &Search, query: Option<&str>, subreddit: Option<&str>) -> Html {
        html! {
            form.search-form action="/post-search" method="get" role="search" {
                div.search-bar {
                    input.search-input type="text" name="q" placeholder="type in a search term..." value=[query] required;
                    button.search-button type="submit" { "go" }
                }
                input type="hidden" name="view" value=(self.view());
                (search_options(search, subreddit))
            }
        }
    }

    pub fn search_page(&self, search: &Search) -> Html {
        let content = html! {
            div.hero {
                h1 { "search subreddits" }
                (self.community_search_form(""))
                hr;
                h1 { "search posts" }
                (self.post_search_form(search, None, None))
                p {
                    "you can narrow search results using filters:" br;
                    ul {
                        @for (name, value, meaning) in FILTERS {
                            li { strong { (name) ":" em { (value) } } "\u{a0}\u{a0}\u{a0}\u{a0}" (meaning) }
                        }
                    }
                    "example:" br; "\u{a0}\u{a0}\u{a0}\u{a0}"
                    code { "subreddit:iowa site:x.com elections" }
                }
            }
        };
        self.layout_with("search subreddits", subscription_script(), &here(), content)
    }

    /// `found` holds the communities a search for `query` found and a note
    /// about them.
    pub fn community_search_page(&self, query: &str, found: Option<(&[Value], &str)>) -> Html {
        let content = html! {
            div.hero {
                h1 { "search subreddits" }
                (self.community_search_form(query))
                @if let Some((communities, message)) = found {
                    div.search-message { i { (message) } }
                    div.search-results {
                        @for community in communities {
                            @let name = show(community.at("data").at("display_name"));
                            div.search-result {
                                div.sub-title {
                                    h3 { a href={ "/r/" (name) "?sort=" (self.sort()) "&view=" (self.view()) } { "r/" (name) } }
                                    div #button-container { (toggle_button(&name, self.subscriptions.contains(&name))) }
                                }
                                @if let Some(description) = community.at("data").text("public_description") {
                                    p { (description) }
                                }
                            }
                        }
                    }
                }
            }
        };
        self.layout_with("search subreddits", subscription_script(), &here(), content)
    }
}

impl PostSearch<'_> {
    pub fn page(&self, page: &Page) -> Html {
        let search = self.search;
        let href = |changed: &Search| search_href(changed, page.view());
        let subreddit = Some(search.subreddit.as_str()).filter(|name| !name.is_empty());
        let posts = Posts { page, subreddit: None, subscribed: self.subscribed, current_url: self.current_url };
        let content = html! {
            div.hero {
                h1 { "search posts" }
                (page.post_search_form(search, Some(&search.q), subreddit))
                @if !self.communities.is_empty() {
                    section.search-communities aria-label="Matching subreddits" {
                        h2 { "subreddits" }
                        @for community in self.communities { (self.community(community.at("data"), page.view(), href)) }
                        p.search-more {
                            "view more: "
                            a href={ "/sub-search?q=" (encode_component(&search.q)) "&view=" (page.view()) } { "next ›" }
                        }
                    }
                }
                @if !search.q.is_empty() { (search_menus(search, href)) }
                @if let Some(message) = self.message { div.search-message { i { (message) } } }
            }
            @if !self.items.is_empty() {
                div #posts-container {
                    @for item in self.items { (posts.post(item.at("data"), None)) }
                }
                @if let Some(after) = self.after {
                    (next_link(&href(&Search {
                        after: after.into(),
                        count: search.count + self.items.len() as i64,
                        ..search.clone()
                    })))
                }
            }
        };
        page.layout_with("search posts", subscription_script(), &here(), content)
    }

    fn community(&self, community: &Value, view: &str, href: impl Fn(&Search) -> String) -> Html {
        let name = show(community.at("display_name"));
        let within = Search { subreddit: name.clone(), restrict: true, ..self.search.first_page() };
        html! {
            div.search-community {
                h3.search-community-name { a href={ "/r/" (name) "?view=" (view) } { (name) } }
                p.search-community-meta {
                    (subscribe_button(&name, self.subscribed.contains(&name.to_lowercase())))
                    "r/" (name)
                    @if community.has("subscribers") { " · " (whole_number(community.at("subscribers"))) " readers" }
                    @if community.is("created_utc") { " · a community for " (age(community.at("created_utc"))) }
                }
                @if let Some(description) = community.text("public_description") {
                    p.search-community-description { (description) }
                }
                a.search-within href=(href(&within)) { "search within r/" (name) }
            }
        }
    }
}
