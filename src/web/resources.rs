//! The files reddont serves as they are: its stylesheets, scripts and icons,
//! and dash.js.
use super::{Reply, Request, files};
use crate::env;
use crate::js::decode_component;
use crate::utils::assets::{Assets, KEPT};
use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, Response, header};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub struct Resources {
    /// URL prefixes and the folders served there, in the order they're tried.
    roots: Vec<(&'static str, PathBuf)>,
    pub assets: Arc<Assets>,
}

/// Where the files are: REDDONT_RESOURCES, or beside the program as it's
/// installed or built. They stay files, so an instance can add a stylesheet of
/// its own for REDDONT_THEME.
fn resource_dir() -> PathBuf {
    if let Some(dir) = env::non_empty("REDDONT_RESOURCES") {
        return dir.into();
    }
    // Whoever could start it from another path could as well set REDDONT_RESOURCES.
    // nosemgrep: rust.lang.security.current-exe.current-exe
    let program = std::env::current_exe().ok();
    let folder = program.as_deref().and_then(Path::parent);
    let beside = folder.map(|folder| [folder.join("src"), folder.join("../share/reddont")]);
    let candidates = beside.into_iter().flatten().chain(["src".into()]);
    candidates.into_iter().find(|dir| dir.join("public").is_dir()).unwrap_or_else(|| "src".into())
}

fn content_type(file: &Path) -> &'static str {
    match file.extension().and_then(|extension| extension.to_str()).unwrap_or("") {
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "ico" => "image/vnd.microsoft.icon",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// `path` below `dir`, unless it leads out of it or names a hidden file.
fn file_below(dir: &Path, path: &str) -> Option<PathBuf> {
    let path = Path::new(path);
    let is_plain =
        |part: Component| matches!(part, Component::Normal(name) if !name.as_encoded_bytes().starts_with(b"."));
    (path.components().next().is_some() && path.components().all(is_plain)).then(|| dir.join(path))
}

impl Resources {
    pub fn find() -> Self {
        let dir = resource_dir();
        let public = dir.join("public");
        let vendor = dir.join("vendor");
        let assets = Assets::new(vec![("/vendor/".into(), vendor.clone()), ("/".into(), public.clone())]);
        Resources {
            roots: vec![("/", public), ("/", dir.join("assets")), ("/vendor/", vendor)],
            assets: Arc::new(assets),
        }
    }

    /// The file at the request's address, if there is one.
    pub async fn serve(&self, request: &Request) -> Option<Response<Body>> {
        if request.method != Method::GET && request.method != Method::HEAD {
            return None;
        }
        let path = decode_component(request.path()).filter(|path| !path.contains('\0'))?;
        for (prefix, dir) in &self.roots {
            let Some(file) = path.strip_prefix(prefix).and_then(|path| file_below(dir, path)) else { continue };
            // Only the current version's address may be kept: an old page's
            // address serves the new contents.
            let version = request.query.get("v").and_then(|version| version.as_str());
            let kept = if self.assets.is_current(&file, version) { KEPT } else { "public, max-age=0" };
            let mut headers = HeaderMap::new();
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(kept));
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type(&file)));
            if let Some(response) = files::send(&request.method, &request.headers, &file, headers).await {
                return Some(response);
            }
        }
        None
    }
}

impl From<Reply> for Response<Body> {
    fn from(reply: Reply) -> Self {
        let mut response = Response::new(Body::from(reply.body));
        *response.status_mut() = reply.status;
        *response.headers_mut() = reply.headers;
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_cannot_leave_the_folder() {
        let dir = Path::new("/srv/public");
        assert_eq!(file_below(dir, "icons/a.png"), Some("/srv/public/icons/a.png".into()));
        for path in ["", "../secret", "a/../../secret", "/etc/passwd", ".env", "icons/.hidden"] {
            assert_eq!(file_below(dir, path), None, "{path}");
        }
    }

    #[test]
    fn files_have_the_type_of_their_ending() {
        for (file, kind) in [
            ("a.html", "text/html; charset=utf-8"),
            ("a.txt", "text/plain; charset=utf-8"),
            ("a.ico", "image/vnd.microsoft.icon"),
            ("a.jpeg", "image/jpeg"),
            ("a.gif", "image/gif"),
            ("a.webp", "image/webp"),
            ("a.woff", "font/woff"),
            ("a.woff2", "font/woff2"),
            ("a", "application/octet-stream"),
        ] {
            assert_eq!(content_type(Path::new(file)), kind);
        }
    }
}
