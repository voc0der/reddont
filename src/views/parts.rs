//! Building blocks shared by the pages. Those marked .d-only are old reddit's
//! desktop layout and stay hidden on phones; those marked .m-only are the
//! reddit-style mobile layout and stay hidden until mobile.css applies.
use super::format::{age, compact_count, decode_entities, safe_color, score, whole_number};
use super::{Page, icons};
use crate::js::{Json, NULL, show};
use crate::utils::reddit_search::{SEARCH_TIMES, Search};
use maud::{Html, html};
use serde_json::Value;

/// A flair's text, whole or in parts, and whether its color wants light or dark
/// text.
fn flair_parts(post: &Value) -> &[Value] {
    if post.at("link_flair_type") == "richtext" { post.items("link_flair_richtext") } else { &[] }
}

fn flair_tone(post: &Value, color: Option<&str>) -> &'static str {
    match color {
        None => "is-plain",
        Some(_) if post.at("link_flair_text_color") == "light" => "is-light",
        Some(_) => "is-dark",
    }
}

/// The classes of a link to an author, who may be the thread's submitter or
/// speak as a moderator or admin.
pub fn author_class(is_submitter: bool, role: Option<&str>) -> String {
    let mut class = String::from("author");
    if is_submitter {
        class.push_str(" submitter");
    }
    if let Some(role) = role {
        class.push(' ');
        class.push_str(role);
    }
    class
}

fn part_text(part: &Value) -> String {
    decode_entities(&show(part.at("t")))
}

/// Link flair beside the title. Coloured flair keeps its colour as a border in
/// night mode and as a fill in light mode, as RES and old reddit show it.
pub fn link_flair(post: &Value) -> Html {
    let parts = flair_parts(post);
    let text = if parts.is_empty() {
        decode_entities(&show(post.at("link_flair_text")))
    } else {
        parts.iter().filter(|part| part.at("e") == "text").map(part_text).collect()
    };
    let text = text.trim();
    let color = safe_color(post.at("link_flair_background_color"));
    html! {
        @if !text.is_empty() {
            span.linkflairlabel.d-only.(flair_tone(post, color)) title=(text) style=[color.map(|color| format!("--flair-color:{color}"))] { (text) }
        }
    }
}

/// The desktop sort and time menus' labels, as old reddit's forms and result
/// menus write them.
const SEARCH_FORM_SORTS: [&str; 5] = ["relevance", "new", "hot", "top", "comments"];

fn form_time(time: &str) -> &'static str {
    match time {
        "hour" => "this hour",
        "day" => "today",
        "week" => "this week",
        "month" => "this month",
        "year" => "this year",
        _ => "all time",
    }
}

pub fn menu_time(time: &str) -> &'static str {
    match time {
        "hour" => "past hour",
        "day" => "past 24 hours",
        "week" => "past week",
        "month" => "past month",
        "year" => "past year",
        _ => "all time",
    }
}

/// A search form's checkboxes and selects. With subreddit, the search can be
/// limited to that community.
pub fn search_options(search: &Search, subreddit: Option<&str>) -> Html {
    let times = ["all", "hour", "day", "week", "month", "year"];
    html! {
        div.search-options {
            @if let Some(subreddit) = subreddit {
                label {
                    input type="checkbox" name="restrict_sr" value="on" checked[search.restrict];
                    " limit my search to r/" (subreddit)
                }
                input type="hidden" name="sr" value=(subreddit);
            }
            label {
                input type="checkbox" name="include_over_18" value="on" checked[search.nsfw];
                " include NSFW results"
            }
            div.search-selects {
                label {
                    "Sort:"
                    select name="sort" {
                        @for sort in SEARCH_FORM_SORTS {
                            option value=(sort) selected[sort == search.sort] { (sort) }
                        }
                    }
                }
                label {
                    "Time:"
                    select name="t" {
                        @for time in times {
                            option value=(time) selected[time == search.t] { (form_time(time)) }
                        }
                    }
                }
            }
        }
    }
}

/// The results' "sorted by" and "links from" menus. `href` links to the same
/// search with one option changed.
pub fn search_menus(search: &Search, href: impl Fn(&Search) -> String) -> Html {
    let choice = |label: &str, selected: bool, changed: Search| {
        html! { a.choice.selected[selected] href=(href(&changed)) { (label) } }
    };
    html! {
        div.menuarea.search-menus {
            h2 { "posts" }
            span.dropdown-title { "sorted by:" }
            details.dropdown.lightdrop {
                summary { (search.sort) }
                div.drop-choices {
                    @for sort in SEARCH_FORM_SORTS {
                        (choice(sort, sort == search.sort, Search { sort: sort.into(), ..search.first_page() }))
                    }
                }
            }
            span.dropdown-title { "links from:" }
            details.dropdown.lightdrop {
                summary { (menu_time(&search.t)) }
                div.drop-choices {
                    @for time in SEARCH_TIMES {
                        (choice(menu_time(time), time == search.t, Search { t: time.into(), ..search.first_page() }))
                    }
                }
            }
        }
    }
}

/// old reddit's join/leave toggle, wired to the same toggleJoin() as the mobile
/// Join button.
pub fn subscribe_button(subreddit: &str, joined: bool) -> Html {
    html! {
        button.subscribe-button.is-joined[joined] type="button" data-join-sub=(subreddit) data-joined=(u8::from(joined)) data-join-label="join" data-joined-label="leave" onclick="toggleJoin(this)" {
            @if joined { "leave" } @else { "join" }
        }
    }
}

/// old reddit's save link for a post or comment, by fullname; it reads "unsave"
/// once saved. toggleSave() in page.js flips every copy of it on the page, and
/// the mobile menu's Save item.
pub fn save_button(name: &str, saved: bool) -> Html {
    html! {
        button.save-button type="button" data-save-name=(name) data-saved=(u8::from(saved)) data-save-label="save" data-saved-label="unsave" onclick="toggleSave(this)" {
            @if saved { "unsave" } @else { "save" }
        }
    }
}

/// The Save item in a post's or comment's ⋯ menu, wired to the same
/// toggleSave() as desktop's save link.
pub fn save_menu_item(name: &str, saved: bool) -> Html {
    html! {
        button.m-menu-item.m-save-item type="button" data-save-name=(name) data-saved=(u8::from(saved)) data-save-label="Save" data-saved-label="Unsave" onclick="toggleSave(this)" {
            (icons::SAVE)
            span.save-label { @if saved { "Unsave" } @else { "Save" } }
        }
    }
}

pub fn community_color(community: &Value) -> &str {
    safe_color(community.at("primary_color")).or_else(|| safe_color(community.at("key_color"))).unwrap_or("#d93900")
}

pub fn share_pill(url: &str, title: &str) -> Html {
    html! {
        button.m-pill.m-share.m-only type="button" onclick="sharePost(this)" data-url=(url) data-title=(title) aria-label="Share" {
            span.m-pill-icon { (icons::SHARE) }
        }
    }
}

pub fn join_button(subreddit: &str, joined: bool, small: bool) -> Html {
    html! {
        button.m-join.m-join-sm[small].is-joined[joined] type="button" data-join-sub=(subreddit) data-joined=(u8::from(joined)) onclick="toggleJoin(this)" {
            @if joined { "Joined" } @else { "Join" }
        }
    }
}

/// The ⋯ button: a <details> dropdown with these menu items.
pub fn overflow_menu(label: &str, small: bool, items: Html) -> Html {
    html! {
        details.m-overflow {
            summary.m-overflow-btn aria-label=(label) {
                @if small { (icons::OVERFLOW_SM) } @else { (icons::OVERFLOW) }
            }
            div.m-menu { (items) }
        }
    }
}

/// A community's initial on a color picked from its name, for phone lists that
/// know only the name: the navigation drawer and the subscriptions page. Every
/// color keeps the white initial at 4.5:1 or better.
pub fn initial_avatar(name: &str) -> Html {
    const COLORS: [&str; 10] =
        ["#b91c1c", "#c2410c", "#a16207", "#15803d", "#0f766e", "#0369a1", "#4338ca", "#7e22ce", "#be185d", "#475569"];
    // FNV-1a: a multiply-by-31 hash, taken modulo 10, is little more than the
    // sum of the letters and crowds names onto a few colors.
    let units = name.to_lowercase();
    let hash =
        units.encode_utf16().fold(0x811c_9dc5_u32, |hash, unit| (hash ^ u32::from(unit)).wrapping_mul(0x0100_0193));
    let color = COLORS[hash as usize % COLORS.len()];
    let initial = name.chars().next().map(|first| first.to_uppercase().to_string()).unwrap_or_default();
    html! {
        span.m-sub-avatar.m-only aria-hidden="true" style={ "background-color:" (color) } { (initial) }
    }
}

/// The score, hidden while Reddit hides it.
fn shown_score(value: &Value, hidden: bool, print: fn(&Value) -> String) -> String {
    if hidden { "•".into() } else { print(value) }
}

impl Page {
    fn vote_arrow(&self, thing: &Value, name: &str, up: bool, mobile: bool) -> Html {
        let classes = match (mobile, up) {
            (true, _) => "m-pill-icon",
            (false, true) => "arrow up",
            (false, false) => "arrow down",
        };
        let icon = html! {
            @if mobile {
                @if up { (icons::UPVOTE) } @else { (icons::DOWNVOTE) }
            }
        };
        html! {
            @if self.can_write && !thing.is("archived") {
                button.reddit-vote.(classes) type="button" data-vote-id=(name) value=(if up { "1" } else { "-1" }) aria-label=(if up { "Upvote" } else { "Downvote" }) aria-pressed=(thing.at("likes") == up) { (icon) }
            } @else {
                span class=(classes) { (icon) }
            }
        }
    }

    /// The vote arrows and score at the left of a post or comment.
    pub fn midcol(&self, points: Option<&Value>, hidden: bool, thing: &Value, name: &str) -> Html {
        let votes = self.can_write && !thing.is("archived");
        let live = self.can_write && !hidden;
        html! {
            div.midcol.d-only aria-hidden=[(!votes).then_some("true")] {
                (self.vote_arrow(thing, name, true, false))
                @if let Some(points) = points {
                    span.score data-vote-score=[live.then_some(name)] data-score=[live.then(|| show(points))] {
                        (shown_score(points, hidden, score))
                    }
                }
                (self.vote_arrow(thing, name, false, false))
            }
        }
    }

    pub fn vote_pill(&self, points: &Value, name: &str, thing: &Value, comment: bool) -> Html {
        let hidden = thing.is(if comment { "score_hidden" } else { "hide_score" });
        let live = self.can_write && !hidden;
        html! {
            span class=(if comment { "m-comment-vote" } else { "m-pill m-vote m-only" }) aria-label="Votes" {
                (self.vote_arrow(thing, name, true, true))
                span.m-vote-count data-vote-score=[live.then_some(name)] data-score=[live.then(|| show(points))] {
                    (shown_score(points, hidden, compact_count))
                }
                (self.vote_arrow(thing, name, false, true))
            }
        }
    }

    pub fn flair(&self, post: &Value) -> Html {
        let parts = flair_parts(post);
        let color = safe_color(post.at("link_flair_background_color"));
        html! {
            @if post.is("link_flair_text") || !parts.is_empty() {
                span.m-flair.m-only.(flair_tone(post, color)) style=[color.map(|color| format!("background-color:{color}"))] {
                    @for part in parts {
                        @if part.at("e") == "text" {
                            (part_text(part))
                        } @else if part.at("e") == "emoji" {
                            @if let Some(url) = self.safe_image_url(part.at("u")) {
                                img.m-flair-emoji src=(url) alt=(show(part.at("a"))) loading="lazy";
                            }
                        }
                    }
                    @if parts.is_empty() { (decode_entities(&show(post.at("link_flair_text")))) }
                }
            }
        }
    }

    pub fn community_avatar(&self, community: &Value, href: &str) -> Html {
        html! {
            a.m-community-avatar href=(href) aria-hidden="true" tabindex="-1" {
                @if let Some(icon) = self.community_icon(community) {
                    img src=(icon) alt="" loading="lazy";
                } @else {
                    span.m-community-fallback style={ "background-color:" (community_color(community)) } { "r/" }
                }
            }
        }
    }

    /// old reddit's sidebar search. Its options open while the box has focus;
    /// on a community's pages the search starts limited to that subreddit.
    pub fn search_box(&self, subreddit: Option<&str>) -> Html {
        let view = self.view();
        let search =
            Search { sort: "relevance".into(), t: "all".into(), restrict: subreddit.is_some(), ..Search::default() };
        html! {
            form.search-box action="/post-search" method="get" role="search" {
                input type="search" name="q" placeholder="search" aria-label="Search posts" autocomplete="off";
                input type="hidden" name="view" value=(view);
                button type="submit" aria-label="Search" { (icons::SEARCH) }
                div.search-expando {
                    (search_options(&search, subreddit))
                    p.search-advanced {
                        "advanced search: "
                        a href={ "/search?view=" (view) } { "by author, subreddit..." }
                    }
                }
            }
        }
    }

    /// The sidebar's community box. `description` is the decoded sidebar
    /// markdown from about.json; without it the short public description shows.
    pub fn titlebox(&self, community: &Value, subreddit: &str, joined: bool, description: Option<&str>) -> Html {
        let name = community.text("display_name").unwrap_or(subreddit);
        let online = online(community);
        html! {
            div.titlebox {
                h1.titlebox-name {
                    a href={ "/r/" (name) "?view=" (self.view()) } { (name) }
                }
                (subscribe_button(subreddit, joined))
                @if community.has("subscribers") {
                    p.titlebox-counts {
                        span.number { (whole_number(community.at("subscribers"))) }
                        " " span.word { "readers" }
                        @if let Some(online) = online {
                            br;
                            span.number { (whole_number(online)) }
                            " " span.word { "users here now" }
                        }
                    }
                }
                @if let Some(description) = description {
                    div.usertext-body { (Html::from_already_escaped(description.into())) }
                } @else if let Some(description) = community.text("public_description") {
                    div.usertext-body {
                        div.md { p { (description) } }
                    }
                }
                @if community.is("created_utc") {
                    p.titlebox-age { "a community for " (age(community.at("created_utc"))) }
                }
            }
        }
    }
}

/// How many readers a community says are there now.
pub fn online(community: &Value) -> Option<&Value> {
    ["accounts_active", "active_user_count"].into_iter().find(|name| community.is(name)).map(|name| community.at(name))
}

/// A post's score, or its upvotes where Reddit leaves the score out.
pub fn points(thing: &Value) -> &Value {
    if thing.has("score") { thing.at("score") } else { thing.get("ups").unwrap_or(&NULL) }
}
