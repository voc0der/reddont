//! Reddit entity-escapes the HTML and the text sources in its listings.
use crate::js::Json;
use serde_json::Value;

pub fn decode(text: &str) -> String {
    htmlize::unescape(text).into_owned()
}

/// Decodes a field in place when it holds text.
pub fn decode_field(data: &mut Value, field: &str) {
    if let Some(Value::String(text)) = data.get_mut(field) {
        *text = decode(text);
    }
}

/// Decodes a post's HTML, and that of the post it crossposts. Listings wrap
/// submissions in `data`; comment pages return the submission directly.
pub fn unescape_self_text(post: &mut Value) {
    let submission = if post.is("data") { &mut post["data"] } else { post };
    decode_field(submission, "selftext_html");
    if let Some(Value::Array(parents)) = submission.get_mut("crosspost_parent_list")
        && let Some(parent) = parents.first_mut()
    {
        unescape_self_text(parent);
    }
}

/// Decodes a comment's HTML and source, and those of its replies.
pub fn unescape_comment(comment: &mut Value) {
    let Some(data) = comment.get_mut("data") else { return };
    decode_field(data, "body_html");
    decode_field(data, "body");
    if let Some(Value::Array(replies)) = data.pointer_mut("/replies/data/children") {
        replies.iter_mut().for_each(unescape_comment);
    }
}

/// Decodes a post opened on its own page. Its source is decoded too, for edit,
/// which opens with the text as written.
pub fn unescape_submission(post: &mut Value) {
    unescape_self_text(post);
    let data = if post.is("data") { &mut post["data"] } else { post };
    decode_field(data, "selftext");
}
