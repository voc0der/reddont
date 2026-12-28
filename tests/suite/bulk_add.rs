//! Pasting many communities to subscribe to at once.
use crate::tab::Tab;
use serde_json::json;

/// The bulk-add section as src/views/feed.rs renders it, with this typed in.
fn type_names(text: &str) -> Tab {
    let tab = Tab::open(
        r#"<div id="bulk-add-container"><textarea id="bulk-input"></textarea>
        <div id="bulk-tags-container"></div><div id="bulk-feedback"></div></div>"#,
    );
    tab.load("views/scripts/subscriptions.js");
    tab.run(r#"document.dispatch("DOMContentLoaded", document)"#);
    tab.set("#bulk-input", "value", text);
    tab.dispatch("input", "#bulk-input", json!({}));
    tab
}

fn names(tab: &Tab) -> Vec<String> {
    let names = tab.all(".bulk-tag", "childNodes[0].textContent.trim()");
    names.iter().map(|name| name.as_str().unwrap().to_string()).collect()
}

#[test]
fn each_name_gets_one_tag() {
    let tab = type_names("programming, r/webdev\ntechnology webdev");
    assert_eq!(names(&tab), ["r/programming", "r/webdev", "r/technology"]);
}

#[test]
fn markup_in_the_pasted_text_shows_as_text() {
    let tab = type_names(r#"<img/src="x"/onerror="alert(1)"> <b>bold</b>"#);
    assert_eq!(names(&tab), [r#"r/<img/src="x"/onerror="alert(1)">"#, "r/<b>bold</b>"]);
    assert_eq!(tab.all("#bulk-tags-container *", "localName"), ["span", "button", "span", "button"]);
}

#[test]
fn a_tags_button_removes_it_whatever_its_name() {
    let tab = type_names("first it's');alert(1)// last");
    tab.run(r#"document.dispatch("click", document.querySelectorAll(".bulk-tag button")[1])"#);
    assert_eq!(names(&tab), ["r/first", "r/last"]);
    assert_eq!(tab.recorded("alerts"), json!([]));
}
