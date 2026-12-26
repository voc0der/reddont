use super::{first_text, is_base36};
use crate::js::{Json, parse_int};
use crate::params::Params;
use serde_json::Value;
use std::collections::HashSet;

const FEED_SORTS: [&str; 5] = ["hot", "new", "rising", "controversial", "top"];
const COMMUNITY_TIMES: [&str; 6] = ["hour", "day", "week", "month", "year", "all"];
const WEEK: f64 = 7.0 * 86400.0;
const MAX_FEED_PAGES: usize = 5;
pub const FEED_PAGE_SIZE: usize = 25;
/// The most Reddit lists at once, and how many posts a feed page looks through
/// before it settles for fewer than FEED_PAGE_SIZE.
const MAX_LISTING_SIZE: usize = 100;
const ENOUGH_SCANNED: usize = 100;

fn feed_time(time: &str) -> Option<f64> {
    match time {
        "hour" => Some(3600.0),
        "day" => Some(86400.0),
        "week" => Some(WEEK),
        _ => None,
    }
}

pub fn is_recent_feed(subreddit: &str) -> bool {
    subreddit.eq_ignore_ascii_case("all") || subreddit.eq_ignore_ascii_case("popular")
}

#[derive(Clone, Debug, PartialEq)]
pub struct FeedQuery {
    pub sort: String,
    pub t: String,
    pub view: String,
    pub after: Option<String>,
    pub count: i64,
}

impl FeedQuery {
    /// The query as the parameters of a link, the cursor only when it has one.
    pub fn params(&self) -> Params {
        let mut params = Params::new().with("sort", &self.sort).with("t", &self.t).with("view", &self.view);
        if let Some(after) = &self.after {
            params.set("after", after);
            params.set("count", self.count.to_string());
        }
        params
    }
}

/// Home, all and popular have a hard age cap. Community listings must remain
/// useful when they are quiet.
pub fn parse_feed_query(query: &Value, recent_only: bool) -> FeedQuery {
    let sort = first_text(query, "sort").filter(|sort| FEED_SORTS.contains(sort)).unwrap_or("hot");
    let time = first_text(query, "t");
    let t = if recent_only {
        time.filter(|time| feed_time(time).is_some()).unwrap_or("week")
    } else {
        time.filter(|time| COMMUNITY_TIMES.contains(time)).unwrap_or("all")
    };
    let after = first_text(query, "after")
        .filter(|after| after.get(..3).is_some_and(|kind| kind.eq_ignore_ascii_case("t3_")))
        .filter(|after| is_base36(&after[3..].to_ascii_lowercase()));
    let count = match (after, query.get("count")) {
        (Some(_), Some(Value::Number(count))) => count.as_i64().unwrap_or(0),
        (Some(_), _) => first_text(query, "count").and_then(parse_int).unwrap_or(0),
        (None, _) => 0,
    };
    FeedQuery {
        sort: sort.into(),
        t: t.into(),
        view: if first_text(query, "view") == Some("card") { "card" } else { "compact" }.into(),
        after: after.map(String::from),
        count: count.max(0),
    }
}

/// A page of posts, or of posts and comments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub after: Option<String>,
    pub items: Vec<Value>,
    /// When a snapshot of the page stops being recent, in ms since 1970.
    pub expires_at: Option<f64>,
}

fn created(post: &Value) -> Option<f64> {
    post.at("data").at("created_utc").as_f64()
}

/// A feed page. `$get_page` asks Reddit for one listing with the parameters
/// it's given. A macro, as the listing may be read in several requests, each
/// borrowing the caller.
#[macro_export]
macro_rules! browser_listing {
    ($query:expr, $recent_only:expr, |$params:ident| $get_page:expr) => {{
        let now = $crate::js::now_ms() / 1000.0;
        $crate::browser_listing!($query, $recent_only, now, |$params| $get_page)
    }};
    ($query:expr, $recent_only:expr, $now:expr, |$params:ident| $get_page:expr) => {{
        let mut scan = $crate::utils::reddit_listing::Scan::new($query, $recent_only, $now);
        loop {
            let $params = scan.next_request();
            let listing: Option<$crate::utils::reddit_listing::Listing> = $get_page;
            match listing {
                None => break None,
                Some(listing) => {
                    if let Some(page) = scan.add(listing) {
                        break Some(page);
                    }
                }
            }
        }
    }};
}

/// Builds a feed page from Reddit's listings.
///
/// A community's page is one listing: a stable partition puts the last week's
/// posts first, for every sort, and keeps every post and the original cursor,
/// so reordering cannot skip older posts.
///
/// Home, all and popular filter the native listing in place: hot and rising
/// are not chronological, so it neither re-sorts by date or score nor stops at
/// the first expired post. It fetches ahead to fill gaps without skipping
/// eligible posts at a page boundary. The JSON/RSS API deliberately keeps its
/// independent historical time ranges.
pub struct Scan {
    query: FeedQuery,
    recent_only: bool,
    now: f64,
    /// How far back, in seconds, the time range reaches.
    range: f64,
    posts: Vec<Value>,
    seen_posts: HashSet<String>,
    seen_cursors: HashSet<String>,
    after: Option<String>,
    scanned: usize,
    pages: usize,
}

impl Scan {
    pub fn new(query: &FeedQuery, recent_only: bool, now: f64) -> Self {
        Scan {
            range: feed_time(&query.t).unwrap_or(WEEK),
            recent_only,
            now,
            posts: Vec::new(),
            seen_posts: HashSet::new(),
            seen_cursors: query.after.iter().cloned().collect(),
            after: query.after.clone(),
            query: query.clone(),
            scanned: 0,
            pages: 0,
        }
    }

    pub fn next_request(&self) -> Params {
        let limit = if self.pages == 0 { FEED_PAGE_SIZE } else { refill_size(self.posts.len(), self.scanned) };
        let mut params =
            Params::new().with("limit", limit.to_string()).with("t", &self.query.t).with("sr_detail", "true");
        if let Some(after) = &self.after {
            params.set("after", after);
            params.set("count", (self.query.count + self.scanned as i64).to_string());
        }
        params
    }

    /// Adds a listing; returns the page once it's complete.
    pub fn add(&mut self, listing: Listing) -> Option<Listing> {
        if !self.recent_only {
            let week_ago = self.now - WEEK;
            let fresh = |post: &Value| created(post).is_some_and(|created| created >= week_ago && created <= self.now);
            let (mut items, older): (Vec<_>, Vec<_>) = listing.items.into_iter().partition(fresh);
            items.extend(older);
            return Some(Listing { after: listing.after, items, expires_at: None });
        }

        self.pages += 1;
        let mut reached_cutoff = false;
        let mut next = listing.after.filter(|after| !after.is_empty());
        let total = listing.items.len();
        for (index, post) in listing.items.into_iter().enumerate() {
            self.scanned += 1;
            let Some(created) = created(&post) else { continue };
            if created < self.now - self.range {
                reached_cutoff |= self.query.sort == "new" && !post.at("data").is("stickied");
                continue;
            }
            let name = post_name(&post);
            if created > self.now || name.is_empty() || !self.seen_posts.insert(name.clone()) {
                continue;
            }
            self.posts.push(post);
            if self.posts.len() == FEED_PAGE_SIZE {
                // A refill can contain more recent posts than this page needs.
                if index + 1 < total {
                    next = Some(name);
                }
                break;
            }
        }

        match next {
            Some(next) if !reached_cutoff && self.seen_cursors.insert(next.clone()) => self.after = Some(next),
            _ => return Some(self.finish(None)),
        }
        // A bounded scan keeps sparse feeds responsive; the continuation still
        // points after the last consumed post, even when this page is empty.
        let done = self.posts.len() == FEED_PAGE_SIZE || self.pages == MAX_FEED_PAGES || self.scanned >= ENOUGH_SCANNED;
        done.then(|| self.finish(self.after.clone()))
    }

    fn finish(&mut self, after: Option<String>) -> Listing {
        // Back-navigation snapshots expire as soon as their oldest post ages
        // out. The browser must not restore results beyond the selected range.
        let oldest = self.posts.iter().filter_map(created).reduce(f64::min);
        let expires_at = oldest.map(|oldest| (oldest + self.range) * 1000.0);
        Listing { after, items: std::mem::take(&mut self.posts), expires_at }
    }
}

fn post_name(post: &Value) -> String {
    let data = post.at("data");
    match (data.text("name"), data.text("id")) {
        (Some(name), _) => name.to_string(),
        (None, Some(id)) => format!("t3_{id}"),
        (None, None) => String::new(),
    }
}

/// How many posts to ask for next, to fill a page that has kept `kept` of the
/// `scanned` posts so far. Each request waits for the one before it, so one
/// larger request beats several small ones; a fifth more than the rate so far
/// calls for makes a second refill unlikely.
fn refill_size(kept: usize, scanned: usize) -> usize {
    if kept == 0 {
        return MAX_LISTING_SIZE;
    }
    let wanted = ((FEED_PAGE_SIZE - kept) as f64 * scanned as f64 * 1.2 / kept as f64).ceil() as usize;
    wanted.clamp(FEED_PAGE_SIZE, MAX_LISTING_SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_post_is_named_by_its_id_when_reddit_leaves_the_name_out() {
        for (data, name) in
            [(json!({ "name": "t3_a", "id": "b" }), "t3_a"), (json!({ "id": "b" }), "t3_b"), (json!({}), "")]
        {
            assert_eq!(post_name(&json!({ "data": data })), name);
        }
    }
}
