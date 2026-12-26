use url::{Position, Url};

pub const FALLBACK: &str = "/";
const BASE: &str = "http://localhost";

/// A path on this site to send a browser to, from a value such as ?redirect=,
/// or the fallback. The result is checked as a browser reads it in a Location
/// header, after the URL parser has resolved it: dot segments can turn an
/// accepted path into one that names another host ("/a/..//evil.com" resolves
/// to "//evil.com").
pub fn safe_redirect_target(value: Option<&str>, fallback: &str) -> String {
    value.and_then(local_target).unwrap_or_else(|| fallback.to_string())
}

fn local_target(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if !trimmed.starts_with('/') || trimmed.starts_with("//") || trimmed.contains(['\\', '\0']) {
        return None;
    }
    let base = Url::parse(BASE).ok()?;
    let parsed = base.join(trimmed).ok()?;
    if parsed.origin() != base.origin() {
        return None;
    }
    // An empty query or fragment ("/a?") adds nothing.
    let mut target = parsed[Position::BeforePath..Position::AfterPath].to_string();
    if let Some(query) = parsed.query().filter(|query| !query.is_empty()) {
        target.push('?');
        target.push_str(query);
    }
    if let Some(fragment) = parsed.fragment().filter(|fragment| !fragment.is_empty()) {
        target.push('#');
        target.push_str(fragment);
    }
    if target.starts_with("//") || base.join(&target).ok()?.origin() != base.origin() {
        return None;
    }
    Some(target)
}
