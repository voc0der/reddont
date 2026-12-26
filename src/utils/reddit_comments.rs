use crate::js::{Json, number};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const MORE_COMMENTS_LIMIT: usize = 100;
const COMMENT_SORTS: [&str; 8] = ["confidence", "top", "new", "controversial", "old", "random", "qa", "live"];

pub fn comment_sort(sort: Option<&str>) -> &'static str {
    COMMENT_SORTS.into_iter().find(|known| Some(*known) == sort).unwrap_or("confidence")
}

struct Node {
    kind: &'static str,
    data: Value,
    replies: Vec<usize>,
}

/// morechildren returns a flat list, with parents not necessarily before
/// replies. Rebuilds the tree before rendering, and keeps every unrequested ID
/// for the next batch.
pub fn expand_more_comments(things: &[Value], children: &[String], parent_id: &str, count: f64) -> Vec<Value> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut comments: HashMap<String, usize> = HashMap::new();
    collect(things, &mut nodes, &mut comments);

    let mut covered: HashSet<String> =
        comments.values().filter_map(|index| nodes[*index].data.at("id").as_str()).map(String::from).collect();
    let mut hidden = 0.0;
    let mut roots = Vec::new();
    for index in 0..nodes.len() {
        if nodes[index].kind == "more" {
            let data = &mut nodes[index].data;
            let ids: Vec<String> = data.items("children").iter().filter_map(Value::as_str).map(String::from).collect();
            let kept: Vec<String> = ids.iter().filter(|id| !covered.contains(*id)).cloned().collect();
            let dropped = ids.len() - kept.len();
            let stated = Some(number(data.at("count"))).filter(|count| !count.is_nan()).unwrap_or(0.0);
            data["children"] = json!(kept);
            if !ids.is_empty() && kept.is_empty() {
                continue;
            }
            let count = (stated - dropped as f64).max(kept.len() as f64);
            data["count"] = json!(count as i64);
            hidden += count;
            covered.extend(kept);
        }
        let parent = nodes[index].data.at("parent_id").as_str().and_then(|name| comments.get(name)).copied();
        match parent {
            Some(parent) if parent != index => nodes[parent].replies.push(index),
            _ => roots.push(index),
        }
    }

    let loaded = comments.len() as f64;
    let mut tree: Vec<Value> = roots.into_iter().map(|root| build(root, &mut nodes)).collect();
    let remaining: Vec<&String> =
        children.iter().skip(MORE_COMMENTS_LIMIT).filter(|id| !covered.contains(*id)).collect();
    if let Some(first) = remaining.first() {
        let count = (count - loaded - hidden).max(remaining.len() as f64);
        tree.push(json!({
            "kind": "more",
            "data": { "id": first, "parent_id": parent_id, "children": remaining, "count": count as i64 },
        }));
    }
    tree
}

fn collect(items: &[Value], nodes: &mut Vec<Node>, comments: &mut HashMap<String, usize>) {
    for thing in items {
        let data = thing.at("data");
        match thing.at("kind").as_str() {
            Some("t1") => {
                let name = format!("t1_{}", data.at("id").as_str().unwrap_or_default());
                if comments.contains_key(&name) {
                    continue;
                }
                let mut own = data.clone();
                own["replies"] = json!("");
                comments.insert(name, nodes.len());
                nodes.push(Node { kind: "t1", data: own, replies: Vec::new() });
                collect(data.at("replies").at("data").items("children"), nodes, comments);
            }
            Some("more") => nodes.push(Node { kind: "more", data: data.clone(), replies: Vec::new() }),
            _ => {}
        }
    }
}

/// Takes a node and its replies out of the list as Reddit nests them.
/// Comments that answer each other in a circle hang from no root, so none is
/// taken twice.
fn build(index: usize, nodes: &mut [Node]) -> Value {
    let mut data = nodes[index].data.take();
    let replies = std::mem::take(&mut nodes[index].replies);
    if !replies.is_empty() {
        let children: Vec<Value> = replies.into_iter().map(|reply| build(reply, nodes)).collect();
        data["replies"] = json!({ "kind": "Listing", "data": { "children": children } });
    }
    json!({ "kind": nodes[index].kind, "data": data })
}
