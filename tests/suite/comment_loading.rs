//! Loading more comments into the page, by hand or as the reader scrolls.
use crate::support::map;
use crate::tab::{Tab, js};
use crate::web::Reply;
use serde_json::{Value, json};

fn comment(id: &str) -> String {
    format!(r#"<div class="comment" id="{id}"><details open><summary>{id}</summary></details></div>"#)
}

/// A comment whose replies start out folded on phones.
fn folded(id: &str) -> String {
    comment(id).replace(r#"class="comment""#, r#"class="comment" data-fold"#)
}

fn action(id: &str) -> String {
    format!("https://reddont.test/comments/abc/more?group={id}")
}

fn group(id: &str) -> String {
    format!(
        r#"<form class="more" id="{id}" action="{}" method="post"><input type="hidden" name="children" value="{id}1,{id}2"><input type="hidden" name="sort" value="top"><button type="submit">more</button><span class="more-status"></span></form>"#,
        action(id)
    )
}

/// A page of comments and groups to load, once it has loaded.
fn page_with(prepare: &str, scrolls: bool, content: &[String]) -> Tab {
    let setting = if scrolls { r#" data-infinite-scroll="1""# } else { "" };
    let tab = Tab::open(&format!(r#"<div class="comments-container"{setting}>{}</div>"#, content.join("")));
    tab.run(prepare);
    tab.load("public/comments.js");
    tab.run(r#"document.dispatch("DOMContentLoaded", document)"#);
    tab
}

fn page(content: &[String]) -> Tab {
    page_with("", false, content)
}

fn loaded(content: &[String]) -> Reply {
    Reply::json(json!({ "html": content.join("") }))
}

/// What the page lists, in order.
fn ids(tab: &Tab) -> Vec<Value> {
    tab.all(".comments-container > *", "id")
}

fn asked(tab: &Tab) -> Vec<String> {
    tab.requests().into_iter().map(|sent| sent.url).collect()
}

fn status(tab: &Tab, id: &str) -> String {
    tab.text(&format!("#{id} .more-status"))
}

/// Whether a group is loading, by what it says to screen readers and its button.
fn is_busy(tab: &Tab, id: &str) -> bool {
    let busy = tab.attribute(&format!("#{id}"), "aria-busy");
    assert!([None, Some("true")].contains(&busy.as_deref()), "{busy:?}");
    let is_busy = busy.is_some();
    assert_eq!(tab.get(&format!("#{id} button"), "disabled"), is_busy);
    is_busy
}

#[test]
fn a_groups_comments_take_its_place() {
    let tab = page(&[comment("first"), group("more")]);
    assert!(tab.submit("#more"));
    assert!(is_busy(&tab, "more"));
    assert_eq!(status(&tab, "more"), " Loading…");
    let sent = &tab.requests()[0];
    assert_eq!((sent.url.clone(), sent.method.as_str()), (action("more"), "POST"));
    assert_eq!(sent.headers, json!({ "Accept": "application/json" }));
    assert_eq!(sent.fields(), map(&[("children", "more1,more2"), ("sort", "top")]));

    tab.answer(loaded(&[comment("c1"), comment("c2")]));
    assert_eq!(ids(&tab), ["first", "c1", "c2"]);
}

#[test]
fn other_forms_are_left_to_the_browser() {
    let tab = page(&[r#"<form class="search" id="search"></form>"#.into()]);
    assert!(!tab.submit("#search"));
    assert!(tab.requests().is_empty());
}

#[test]
fn groups_load_one_at_a_time_and_once() {
    let tab = page(&[group("first"), group("second")]);
    for id in ["#first", "#first", "#second"] {
        tab.submit(id);
    }
    assert_eq!(asked(&tab), [action("first")]);
    assert_eq!(status(&tab, "second"), " Loading…");
    tab.answer(loaded(&[comment("from-first")]));
    assert_eq!(asked(&tab), [action("first"), action("second")]);
    tab.answer(loaded(&[comment("from-second")]));
    assert_eq!(ids(&tab), ["from-first", "from-second"]);
}

#[test]
fn a_group_that_fails_to_load_can_be_tried_again() {
    let tab = page(&[group("more")]);
    for failure in [
        Reply::new(502, "Unavailable"),
        // An expired session redirects the request to the login page.
        Reply::redirect(302, "/login"),
        Reply::json(json!({ "error": "missing html" })),
        Reply::failed("the connection dropped"),
    ] {
        tab.submit("#more");
        tab.answer(failure);
        assert_eq!(ids(&tab), ["more"]);
        assert_eq!(status(&tab, "more"), " Could not load comments. Try again.");
        assert!(!is_busy(&tab, "more"));
        assert_eq!(tab.attribute("#more", "data-auto-failed").as_deref(), Some("1"));
        assert_eq!(tab.attribute("#more", "data-loading"), None);
    }
    tab.submit("#more");
    tab.answer(loaded(&[comment("loaded")]));
    assert_eq!(ids(&tab), ["loaded"]);
}

#[test]
fn marked_replies_are_folded_on_phones_only() {
    for is_phone in [true, false] {
        let tab = page_with(&format!("tab.is_phone = {is_phone}"), false, &[group("more")]);
        tab.submit("#more");
        tab.answer(loaded(&[folded("folded"), comment("open")]));
        assert_eq!(tab.get("#folded > details", "open"), !is_phone);
        assert_eq!(tab.get("#open > details", "open"), true);
    }
}

#[test]
fn focus_moves_into_the_new_comments_only_from_the_group() {
    for (focused, now) in [("#more button", "#reply summary"), ("#elsewhere summary", "#elsewhere summary")] {
        let tab = page(&[comment("elsewhere"), group("more")]);
        tab.eval(&format!("one({}).focus()", js(focused)));
        tab.submit("#more");
        tab.answer(loaded(&[comment("reply")]));
        assert!(tab.is_focused(now), "{focused}");
        let moved = focused != now;
        let options = if moved { json!({ "preventScroll": true }) } else { Value::Null };
        assert_eq!(tab.eval("document.focusOptions"), options);
    }
}

/// The groups that load when they come near the screen.
fn observed(tab: &Tab) -> Value {
    tab.eval("[...tab.observer.targets].map((target) => target.id)")
}

/// The browser reports that a group came near the screen, or left it.
fn report(tab: &Tab, group: &str, is_near: bool) {
    tab.eval(&format!("tab.observer.callback([{{ target: {group}, isIntersecting: {is_near} }}])"));
}

#[test]
fn infinite_scroll_loads_the_last_group_as_it_nears_the_screen() {
    let tab = page_with("", true, &[group("middle"), comment("comment"), group("last")]);
    assert_eq!(tab.eval("tab.observer.options"), json!({ "rootMargin": "200px 0px" }));
    assert_eq!(observed(&tab), json!(["last"]));
    report(&tab, "one('#last')", false);
    assert!(tab.requests().is_empty());

    report(&tab, "one('#last')", true);
    assert_eq!(asked(&tab), [action("last")]);
    assert_eq!(observed(&tab), json!([]));
    tab.answer(loaded(&[comment("loaded"), group("next")]));
    assert_eq!(ids(&tab), ["middle", "comment", "loaded", "next"]);
    assert_eq!(observed(&tab), json!(["next"]));
}

#[test]
fn infinite_scroll_leaves_failed_and_removed_groups_alone() {
    let tab = page_with("", true, &[group("middle"), group("last")]);
    tab.run("globalThis.removed = one('#middle')");
    report(&tab, "one('#last')", true);
    tab.answer(Reply::new(502, "Unavailable"));
    assert_eq!(tab.attribute("#last", "data-auto-failed").as_deref(), Some("1"));

    // Loading another group looks at the page again, but skips the failed one.
    tab.submit("#middle");
    tab.answer(loaded(&[comment("loaded")]));
    assert_eq!((ids(&tab), observed(&tab)), (vec![json!("loaded"), json!("last")], json!([])));
    report(&tab, "removed", true);
    assert_eq!(tab.requests().len(), 2);
}

#[test]
fn groups_wait_for_the_reader_without_the_setting_or_the_browsers_support() {
    for (prepare, scrolls) in [("", false), ("delete globalThis.IntersectionObserver", true)] {
        let tab = page_with(prepare, scrolls, &[group("last")]);
        assert_eq!(tab.eval("tab.observer"), Value::Null);
    }
}
