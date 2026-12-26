//! Files sent from disk, with the conditional and range requests browsers make
//! for them.
use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, Response, StatusCode, header};
use std::io::SeekFrom;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

/// The part of the file a request asks for.
#[derive(Debug, PartialEq)]
enum Range {
    Whole,
    Part { start: u64, length: u64 },
    Unsatisfiable,
}

/// Sends a file with `headers` over its own. None when there's no such file.
pub async fn send(method: &Method, request: &HeaderMap, path: &Path, headers: HeaderMap) -> Option<Response<Body>> {
    let mut file = File::open(path).await.ok()?;
    let metadata = file.metadata().await.ok().filter(|metadata| metadata.is_file())?;
    let size = metadata.len();
    let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
    let since_epoch = modified.duration_since(UNIX_EPOCH).unwrap_or_default();
    let etag = format!("W/\"{size:x}-{:x}\"", since_epoch.as_millis());

    let mut response = Response::new(Body::empty());
    let out = response.headers_mut();
    out.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    out.insert(header::LAST_MODIFIED, HeaderValue::from_str(&httpdate::fmt_http_date(modified)).ok()?);
    out.insert(header::ETAG, HeaderValue::from_str(&etag).ok()?);
    out.extend(headers);

    if is_changed_since_asked(request, &etag, modified) {
        *response.status_mut() = StatusCode::PRECONDITION_FAILED;
        return Some(response);
    }
    if is_fresh(request, Some(&etag), Some(modified)) {
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        response.headers_mut().remove(header::CONTENT_TYPE);
        return Some(response);
    }

    let (start, length) = match requested_range(request, size, &etag, modified) {
        Range::Whole => (0, size),
        Range::Part { start, length } => {
            *response.status_mut() = StatusCode::PARTIAL_CONTENT;
            let range = format!("bytes {start}-{}/{size}", start + length - 1);
            response.headers_mut().insert(header::CONTENT_RANGE, HeaderValue::from_str(&range).ok()?);
            (start, length)
        }
        Range::Unsatisfiable => {
            *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            let range = HeaderValue::from_str(&format!("bytes */{size}")).ok()?;
            response.headers_mut().insert(header::CONTENT_RANGE, range);
            return Some(response);
        }
    };
    response.headers_mut().insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    if method != Method::HEAD {
        if start > 0 {
            file.seek(SeekFrom::Start(start)).await.ok()?;
        }
        *response.body_mut() = Body::from_stream(ReaderStream::new(file.take(length)));
    }
    Some(response)
}

fn text(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok()
}

/// HTTP dates count whole seconds.
fn whole_seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs()
}

fn is_after(modified: SystemTime, date: &str) -> Option<bool> {
    Some(whole_seconds(modified) > whole_seconds(httpdate::parse_http_date(date).ok()?))
}

fn strong(etag: &str) -> &str {
    etag.strip_prefix("W/").unwrap_or(etag)
}

fn lists_etag(list: &str, etag: &str) -> bool {
    list.trim() == "*" || list.split(',').any(|listed| strong(listed.trim()) == strong(etag))
}

fn is_changed_since_asked(request: &HeaderMap, etag: &str, modified: SystemTime) -> bool {
    if let Some(list) = text(request, header::IF_MATCH) {
        return !lists_etag(list, etag);
    }
    text(request, header::IF_UNMODIFIED_SINCE).and_then(|date| is_after(modified, date)).unwrap_or(false)
}

/// Whether the browser's copy is still current. A reload asks for a new one
/// with Cache-Control: no-cache.
pub fn is_fresh(request: &HeaderMap, etag: Option<&str>, modified: Option<SystemTime>) -> bool {
    let (none_match, since) = (text(request, header::IF_NONE_MATCH), text(request, header::IF_MODIFIED_SINCE));
    let reloads = |value: &str| value.split(',').any(|directive| directive.trim() == "no-cache");
    if text(request, header::CACHE_CONTROL).is_some_and(reloads) {
        return false;
    }
    match (none_match, since) {
        (Some(list), _) => list.trim() == "*" || etag.is_some_and(|etag| lists_etag(list, etag)),
        (None, Some(date)) => modified.is_some_and(|modified| is_after(modified, date) == Some(false)),
        (None, None) => false,
    }
}

fn requested_range(request: &HeaderMap, size: u64, etag: &str, modified: SystemTime) -> Range {
    let Some(header) = text(request, header::RANGE) else { return Range::Whole };
    // If-Range asks for the part only of the file the browser already has some of.
    if let Some(condition) = text(request, header::IF_RANGE) {
        let current = if condition.contains('"') {
            condition.contains(etag)
        } else {
            is_after(modified, condition) == Some(false)
        };
        if !current {
            return Range::Whole;
        }
    }
    parse_range(header, size)
}

/// One range, or several that make one; several apart get the whole file.
fn parse_range(header: &str, size: u64) -> Range {
    let Some(list) = header.strip_prefix("bytes=") else { return Range::Whole };
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    for part in list.split(',') {
        let Some((first, last)) = part.trim().split_once('-') else { return Range::Whole };
        let (first, last) = (first.parse::<u64>(), last.parse::<u64>());
        let (start, end) = match (first, last) {
            (Ok(first), Ok(last)) => (first, last),
            (Ok(first), Err(_)) => (first, u64::MAX),
            // The last so many bytes.
            (Err(_), Ok(count)) if count > 0 => (size.saturating_sub(count), u64::MAX),
            _ => continue,
        };
        let end = end.min(size.saturating_sub(1));
        if start <= end && start < size {
            ranges.push((start, end));
        }
    }
    if ranges.is_empty() {
        return Range::Unsatisfiable;
    }
    ranges.sort_unstable();
    let mut whole = ranges[0];
    for (start, end) in &ranges[1..] {
        if *start > whole.1 + 1 {
            return Range::Whole;
        }
        whole.1 = whole.1.max(*end);
    }
    Range::Part { start: whole.0, length: whole.1 - whole.0 + 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_is_cut_to_the_file() {
        assert_eq!(parse_range("bytes=2-4", 10), Range::Part { start: 2, length: 3 });
        assert_eq!(parse_range("bytes=2-", 10), Range::Part { start: 2, length: 8 });
        assert_eq!(parse_range("bytes=-3", 10), Range::Part { start: 7, length: 3 });
        assert_eq!(parse_range("bytes=5-900", 10), Range::Part { start: 5, length: 5 });
        assert_eq!(parse_range("bytes=0-3,4-6", 10), Range::Part { start: 0, length: 7 });
    }

    #[test]
    fn unusable_ranges_get_the_whole_file_or_an_error() {
        assert_eq!(parse_range("bytes=0-1,5-6", 10), Range::Whole);
        assert_eq!(parse_range("items=0-1", 10), Range::Whole);
        assert_eq!(parse_range("bytes=10-", 10), Range::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-", 0), Range::Unsatisfiable);
    }
}
