//! Voting without leaving the page.
use crate::support::map;
use crate::tab::Tab;
use crate::web::Reply;
use serde_json::{Value, json};

/// Something to vote on, with the arrows and scores of the phone and desktop
/// layouts, as src/views/parts.rs renders them.
fn thing(id: &str, score: i64, pressed: Option<&str>) -> String {
    let arrows: String = ["1", "-1"]
        .iter()
        .map(|dir| {
            let is_pressed = pressed == Some(*dir);
            format!(r#"<button data-vote-id="{id}" value="{dir}" aria-pressed="{is_pressed}">vote</button>"#)
        })
        .collect();
    let score = format!(r#"data-vote-score="{id}" data-score="{score}""#);
    format!(
        r#"<div id="{id}"><div class="phone">{arrows}<span class="m-vote-count" {score}>shown</span></div>
        <div class="desktop">{arrows}<p class="tagline"><span class="score" {score}>shown</span></p>
        <div class="votes"><span class="score" {score}>shown</span></div></div></div>"#
    )
}

fn page(things: &[String], remembered: Option<&str>) -> Tab {
    let tab = Tab::open(&format!(r#"<meta name="csrf-token" content="csrf">{}"#, things.join("")));
    if let Some(votes) = remembered {
        remember(&tab, votes);
    }
    tab.load("public/votes.js");
    tab
}

fn remember(tab: &Tab, votes: &str) {
    tab.eval(&format!("sessionStorage.setItem('reddont:votes', {})", json!(votes)));
}

/// The votes the tab remembers, oldest first.
fn remembered(tab: &Tab) -> Value {
    tab.eval("JSON.parse(sessionStorage.getItem('reddont:votes') ?? '{}')")
}

fn arrow(id: &str, layout: &str, dir: &str) -> String {
    format!(r#"#{id} .{layout} > button[value="{dir}"]"#)
}

/// Which arrows are pressed: up and down on the phone, then on the desktop.
fn pressed(tab: &Tab, id: &str) -> [bool; 4] {
    let pressed = tab.all(&format!("#{id} button"), r#"getAttribute("aria-pressed") === "true""#);
    <[bool; 4]>::try_from(pressed.iter().map(|pressed| pressed.as_bool().unwrap()).collect::<Vec<_>>()).unwrap()
}

const NEITHER: [bool; 4] = [false; 4];
const UP: [bool; 4] = [true, false, true, false];
const DOWN: [bool; 4] = [false, true, false, true];

/// The scores shown: the phone's, a comment's and a post's.
fn scores(tab: &Tab, id: &str) -> Vec<Value> {
    tab.all(&format!("#{id} [data-score]"), "textContent")
}

fn pageshow(tab: &Tab, persisted: bool) {
    tab.eval(&format!("tab.listeners.pageshow({{ persisted: {persisted} }})"));
}

#[test]
fn a_vote_shows_in_both_layouts_only_once_reddit_confirms_it() {
    let tab = page(&[thing("t1_abc", 12345, None)], None);
    assert!(tab.click(&arrow("t1_abc", "phone", "1")));
    assert_eq!(tab.all("button", "disabled"), [true; 4]);
    // A second press while the first is on its way.
    tab.click(&arrow("t1_abc", "phone", "-1"));
    let sent = tab.requests();
    assert_eq!((sent.len(), sent[0].url.as_str(), sent[0].method.as_str()), (1, "/reddit/vote", "POST"));
    assert_eq!(sent[0].fields(), map(&[("id", "t1_abc"), ("dir", "1")]));
    assert_eq!(sent[0].headers["X-CSRF-Token"], "csrf");
    assert_eq!((pressed(&tab, "t1_abc"), remembered(&tab)), (NEITHER, json!({})));

    tab.answer(Reply::new(204, ""));
    assert_eq!(pressed(&tab, "t1_abc"), UP);
    assert_eq!(scores(&tab, "t1_abc"), ["12.3K", "12346 points", "12.3k"]);
    assert_eq!(remembered(&tab), json!({ "t1_abc": "1" }));

    // From an upvote to a downvote, and then to none from the other layout.
    for (layout, now, score, dir) in [("desktop", DOWN, "12344 points", "-1"), ("phone", NEITHER, "12345 points", "0")]
    {
        tab.click(&arrow("t1_abc", layout, "-1"));
        tab.answer(Reply::new(204, ""));
        assert_eq!((pressed(&tab, "t1_abc"), &scores(&tab, "t1_abc")[1]), (now, &json!(score)));
        assert_eq!(remembered(&tab), json!({ "t1_abc": dir }));
    }

    tab.click(&arrow("t1_abc", "phone", "1"));
    let refusal = "This instance is read-only.";
    tab.answer(Reply::new(403, refusal).header("content-type", "text/plain; charset=utf-8"));
    assert_eq!(tab.recorded("alerts"), json!([refusal]));
    assert_eq!((pressed(&tab, "t1_abc"), &scores(&tab, "t1_abc")[1]), (NEITHER, &json!("12345 points")));
    assert_eq!(remembered(&tab), json!({ "t1_abc": "0" }));
    assert_eq!(tab.all("button", "disabled"), [false; 4]);
}

#[test]
fn a_page_restored_from_memory_catches_up_with_votes_cast_elsewhere() {
    let things = [
        thing("t3_up", 10, None),
        thing("t1_switch", 7, Some("1")),
        thing("t3_same", 4, Some("-1")),
        thing("t3_bad", 3, None),
    ];
    let votes = json!({
        "t3_up": "1", "t1_switch": "-1", "t3_same": "-1", "t3_absent": "1", "\"],*[data-x=\"": "1", "t3_bad": "2",
    });
    let tab = page(&things, Some(&votes.to_string()));
    // A fresh page already shows Reddit's votes.
    pageshow(&tab, false);
    assert_eq!(pressed(&tab, "t3_up"), NEITHER);
    // Catching up again changes nothing.
    for _ in 0..2 {
        pageshow(&tab, true);
        assert_eq!((pressed(&tab, "t3_up"), pressed(&tab, "t1_switch")), (UP, DOWN));
        assert_eq!(scores(&tab, "t3_up")[1], "11 points");
        assert_eq!(scores(&tab, "t1_switch")[1], "5 points");
        // Already downvoted, so left as rendered, as is one with no such vote.
        assert_eq!(scores(&tab, "t3_same"), ["shown"; 3]);
        assert_eq!(scores(&tab, "t3_bad"), ["shown"; 3]);
    }
}

#[test]
fn the_tab_remembers_its_500_latest_votes() {
    let votes: serde_json::Map<_, _> = (0..500).map(|number| (format!("t3_old{number}"), json!("1"))).collect();
    let things = [thing("t3_new", 5, None), thing("t3_old1", 5, None)];
    let tab = page(&things, Some(&Value::Object(votes).to_string()));
    let vote = |id: &str, dir: &str| {
        tab.click(&arrow(id, "phone", dir));
        tab.answer(Reply::new(204, ""));
        remembered(&tab)
    };
    let ends = |votes: &Value| {
        let ids: Vec<String> = votes.as_object().unwrap().keys().cloned().collect();
        (ids.len(), ids[0].clone(), ids[ids.len() - 1].clone())
    };
    // A new vote pushes out the oldest, and voting on the oldest again keeps it,
    // as the newest.
    assert_eq!(ends(&vote("t3_new", "-1")), (500, "t3_old1".into(), "t3_new".into()));
    let votes = vote("t3_old1", "1");
    assert_eq!(ends(&votes), (500, "t3_old2".into(), "t3_old1".into()));
    assert_eq!(votes["t3_new"], "-1");

    // Storage it can't read starts over.
    remember(&tab, "not json");
    assert_eq!(vote("t3_new", "-1"), json!({ "t3_new": "0" }));
}
