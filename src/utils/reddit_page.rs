//! Old reddit's listing and search pages name their things in order and link
//! the next page. That is all reddont reads from a page: the things themselves
//! come from /api/info.api, as the same JSON a listing returns. A user's
//! comments page lists comments.
use super::is_fullname;
use lol_html::{RewriteStrSettings, element, rewrite_str};
use std::cell::RefCell;
use std::collections::HashMap;
use url::Url;

#[derive(Debug, Default, PartialEq)]
pub struct ListingPage {
    /// The page's things in order, ads skipped.
    pub names: Vec<String>,
    /// Each post's community, where the page gives one.
    pub communities: HashMap<String, String>,
    /// The next page's cursor.
    pub after: Option<String>,
}

fn next_cursor(href: &str) -> Option<String> {
    let url = Url::parse("https://old.reddit.com").ok()?.join(&href.replace("&amp;", "&")).ok()?;
    let (_, after) = url.query_pairs().find(|(name, _)| name == "after")?;
    is_fullname(&after, &["t1", "t3", "t5"]).then(|| after.into_owned())
}

/// None for a page without a listing, such as a login page.
pub fn read_listing_page(html: &str) -> Option<ListingPage> {
    let page = RefCell::new(ListingPage::default());
    let has_listing = RefCell::new(false);
    let next_link: RefCell<Option<Option<String>>> = RefCell::new(None);

    let on_thing = |element: &mut lol_html::html_content::Element| {
        let mut page = page.borrow_mut();
        let Some(name) = element.get_attribute("data-fullname") else { return Ok(()) };
        if !is_fullname(&name, &["t1", "t3", "t5"]) || page.names.contains(&name) {
            return Ok(());
        }
        if element.get_attribute("data-promoted").as_deref() == Some("true") {
            return Ok(());
        }
        if let Some(community) = element.get_attribute("data-subreddit-fullname")
            && is_fullname(&community, &["t5"])
        {
            page.communities.insert(name.clone(), community);
        }
        page.names.push(name);
        Ok(())
    };
    let settings = RewriteStrSettings::new()
        .append_element_content_handler(element!("#siteTable, .search-result-listing, #noresults", |_| {
            *has_listing.borrow_mut() = true;
            Ok(())
        }))
        .append_element_content_handler(element!("#siteTable .thing[data-fullname]", on_thing))
        .append_element_content_handler(element!(".search-result[data-fullname]", on_thing))
        // A page has one next link; only the first one counts.
        .append_element_content_handler(element!(r#"a[rel~="next"]"#, |link| {
            let mut next = next_link.borrow_mut();
            if next.is_none() {
                *next = Some(link.get_attribute("href").and_then(|href| next_cursor(&href)));
            }
            Ok(())
        }));
    rewrite_str(html, settings).ok()?;

    let mut page = page.into_inner();
    page.after = next_link.into_inner().flatten();
    has_listing.into_inner().then_some(page)
}
