use reddont::utils::reddit_comments::expand_more_comments;
use serde_json::{Value, json};
use std::collections::HashSet;

fn comment(id: &str, parent: &str) -> Value {
    json!({ "kind": "t1", "data": { "id": id, "parent_id": parent, "replies": "" } })
}

fn top(id: &str) -> Value {
    comment(id, "t3_post1")
}

fn more(children: &[&str], parent: &str, count: usize) -> Value {
    let id = children.first().unwrap_or(&"_");
    json!({ "kind": "more", "data": { "id": id, "parent_id": parent, "children": children, "count": count } })
}

fn expand(things: &[Value], children: &[String], count: usize) -> Vec<Value> {
    expand_more_comments(things, children, "t3_post1", count as f64)
}

fn numbered(count: usize) -> Vec<String> {
    (0..count).map(|number| format!("c{number}")).collect()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

fn ids(things: &Value) -> Vec<&str> {
    things.as_array().unwrap().iter().map(|thing| thing["data"]["id"].as_str().unwrap()).collect()
}

fn replies(comment: &Value) -> &Value {
    &comment["data"]["replies"]["data"]["children"]
}

#[test]
fn loads_sibling_comments_and_rebuilds_descendants_even_when_they_arrive_first() {
    let things = [
        comment("grandchild", "t1_reply"),
        comment("reply", "t1_first"),
        top("first"),
        top("second"),
        more(&["hidden"], "t1_second", 1),
    ];
    let result = json!(expand(&things, &strings(&["first", "second"]), 2));
    assert_eq!(ids(&result), ["first", "second"]);
    assert_eq!(replies(&replies(&result[0])[0])[0]["data"]["id"], "grandchild");
    assert_eq!(replies(&result[1])[0]["data"]["children"], json!(["hidden"]));
}

#[test]
fn retains_thousands_of_unrequested_comments_across_successive_batches() {
    let mut waiting = numbered(3548);
    let mut loaded = Vec::new();
    while !waiting.is_empty() {
        let things: Vec<Value> = waiting.iter().take(100).map(|id| top(id)).collect();
        let batch = expand(&things, &waiting, waiting.len());
        let comments = batch.iter().filter(|thing| thing["kind"] == "t1");
        loaded.extend(comments.map(|thing| thing["data"]["id"].as_str().unwrap().to_string()));
        let next = batch.iter().find(|thing| thing["kind"] == "more");
        waiting = next.map_or(Vec::new(), |next| serde_json::from_value(next["data"]["children"].clone()).unwrap());
        if let Some(next) = next {
            assert_eq!(next["data"]["count"].as_f64(), Some(waiting.len() as f64));
        }
    }
    assert_eq!(loaded.len(), 3548);
    assert_eq!(loaded.iter().collect::<HashSet<_>>().len(), 3548);
}

#[test]
fn does_not_request_descendants_or_returned_stubs_again_in_the_next_batch() {
    let things = [top("c0"), comment("c100", "t1_c0"), more(&["c101"], "t1_c0", 5)];
    let result = expand(&things, &numbered(103), 200);
    let last = &result.last().unwrap()["data"];
    assert_eq!(last["children"], json!(["c102"]));
    assert_eq!(last["count"].as_f64(), Some(193.0));
}

#[test]
fn removes_duplicates_while_retaining_empty_depth_limit_stubs() {
    let things = [
        top("first"),
        top("first"),
        comment("reply", "t1_first"),
        more(&["reply", "hidden"], "t1_first", 2),
        more(&[], "t1_reply", 0),
    ];
    let result = expand(&things, &strings(&["first"]), 1);
    assert_eq!(result.len(), 1);
    let replies_to_first = replies(&result[0]);
    assert_eq!(replies_to_first[1]["data"]["children"], json!(["hidden"]));
    assert_eq!(replies(&replies_to_first[0])[0]["data"]["children"], json!([]));
}

#[test]
fn keeps_a_comment_once_however_it_arrives_and_nothing_that_isnt_one() {
    let mut nested = top("first");
    nested["data"]["replies"] = json!({ "data": { "children": [comment("reply", "t1_first")] } });
    let post = json!({ "kind": "t3", "data": { "id": "post1" } });
    let things = [nested, comment("reply", "t1_first"), post, more(&["first"], "t3_post1", 1)];
    let result = json!(expand(&things, &strings(&["first"]), 1));
    assert_eq!(ids(&result), ["first"]);
    assert_eq!(ids(replies(&result[0])), ["reply"]);
}

#[test]
fn moves_past_unavailable_ids_without_losing_the_unrequested_remainder() {
    assert_eq!(expand(&[], &numbered(101), 101)[0]["data"]["children"], json!(["c100"]));
    assert!(expand(&[], &strings(&["gone"]), 1).is_empty());
}
