//! The media proxy: its settings, its addresses, and what it serves in each of
//! its modes.
use crate::site::{Page, browser, wait_until};
use crate::support::{TempDir, assert_has, logged, set_env};
use crate::web::{Reply, Sent, Web};
use axum::http::Method;
use reddont::crypto::{hex, sha256};
use reddont::media_proxy::{
    Config, MEDIA_HOSTS, MediaProxy, Mode, PREFIX, media_content_type, proxied_media_url, schedule_sweeps, sweep,
    upstream_media_url,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

const IMAGE: &[u8] = b"0123456789abcdef";
const HOUR: Duration = Duration::from_secs(60 * 60);

fn config(settings: &[(&str, &str)]) -> Config {
    set_env(settings);
    Config::read(Path::new("/data"))
}

#[test]
fn the_proxy_is_off_unless_the_setting_names_a_mode() {
    let off = Config { mode: None, cache_dir: "/data/media-cache".into(), cache_hours: 24.0, warnings: vec![] };
    assert_eq!(config(&[]), off);
    for value in ["off", "false", "0", " "] {
        assert_eq!(config(&[("MEDIA_PROXY", value)]), off, "{value}");
    }
    assert_eq!(config(&[("MEDIA_PROXY", "stream")]).mode, Some(Mode::Stream));
    assert_eq!(config(&[("MEDIA_PROXY", " Disk ")]).mode, Some(Mode::Disk));
}

#[test]
fn settings_the_proxy_cannot_use_are_warned_about() {
    let unusable = config(&[("MEDIA_PROXY", "yes"), ("MEDIA_CACHE_HOURS", "-1")]);
    assert_eq!((unusable.mode, unusable.cache_hours), (None, 24.0));
    let warnings = [
        "MEDIA_PROXY must be stream or disk, not \"yes\"; media loads from Reddit directly.",
        "MEDIA_CACHE_HOURS must be a number of hours, or 0 to keep files; using 24.",
    ];
    assert_eq!(unusable.warnings, warnings);
    assert_eq!(config(&[("MEDIA_CACHE_HOURS", "soon")]).warnings, warnings[1..]);
}

#[test]
fn the_cache_folder_and_how_long_it_keeps_files_can_be_set() {
    let cache = config(&[("MEDIA_PROXY", "disk"), ("MEDIA_CACHE_DIR", "cache"), ("MEDIA_CACHE_HOURS", "0")]);
    assert_eq!((cache.cache_dir, cache.cache_hours), (std::env::current_dir().unwrap().join("cache"), 0.0));
    assert_eq!(config(&[("MEDIA_CACHE_HOURS", "1.5")]).cache_hours, 1.5);
}

#[test]
fn reddits_media_goes_through_the_proxy_with_its_path_and_query() {
    for (url, proxied) in [
        ("https://i.redd.it/abc.png", "/proxy/i.redd.it/abc.png"),
        ("https://preview.redd.it/abc.png?width=640&amp;s=sig", "/proxy/preview.redd.it/abc.png?width=640&amp;s=sig"),
        ("https://V.REDD.IT/clip/DASHPlaylist.mpd?a=1", "/proxy/v.redd.it/clip/DASHPlaylist.mpd?a=1"),
        ("http://b.thumbs.redditmedia.com/t.jpg", "/proxy/b.thumbs.redditmedia.com/t.jpg"),
        ("https://www.redditstatic.com", "/proxy/www.redditstatic.com/"),
    ] {
        assert_eq!(proxied_media_url(url), proxied);
    }
}

#[test]
fn every_other_address_is_left_alone() {
    for url in [
        "https://i.imgur.com/abc.png",
        "https://www.reddit.com/r/test",
        "https://i.redd.it.example.com/abc.png",
        "https://i.redd.it:8443/abc.png",
        "https://user@i.redd.it/abc.png",
        "https://i.redd.it/abc.png#top",
        "/proxy/i.redd.it/abc.png",
        "/nsfw.svg",
        "",
    ] {
        assert_eq!(proxied_media_url(url), url);
    }
}

#[test]
fn the_proxy_leads_only_to_reddits_media_hosts() {
    let upstream = |path: &str| upstream_media_url(path);
    // Pages and the route agree on the hosts.
    for host in MEDIA_HOSTS {
        let url = format!("https://{host}/a/b.png?s=1");
        assert_eq!(upstream(proxied_media_url(&url).strip_prefix(PREFIX).unwrap()), Some(url));
    }
    assert_eq!(upstream("/I.Redd.It/abc.png").unwrap(), "https://i.redd.it/abc.png");
    for path in [
        "/example.com/abc.png",
        "/i.redd.it",
        "//example.com/abc.png",
        "/i.redd.it.example.com/x",
        "/",
        "/i.redd.it/a.png#b",
    ] {
        assert_eq!(upstream(path), None, "{path}");
    }
    for trick in
        ["//example.com/x", "/@example.com/x", "/\\example.com/x", "/../../example.com/x", "/%2F%2Fexample.com"]
    {
        let url = url::Url::parse(&upstream(&format!("/i.redd.it{trick}")).unwrap()).unwrap();
        assert_eq!(url.host_str(), Some("i.redd.it"), "{trick}");
    }
}

#[test]
fn reddits_percent_encoding_is_kept_and_what_a_name_cannot_hold_encoded() {
    for (path, url) in [
        (
            "/preview.redd.it/%E6%97%A5%E6%9C%AC-v0-abc.png?width=640&s=sig",
            "https://preview.redd.it/%E6%97%A5%E6%9C%AC-v0-abc.png?width=640&s=sig",
        ),
        ("/i.redd.it/a%3Fb%23c.png", "https://i.redd.it/a%3Fb%23c.png"),
        ("/i.redd.it/@x.png", "https://i.redd.it/%40x.png"),
        ("/i.redd.it/abc.png?", "https://i.redd.it/abc.png?"),
    ] {
        assert_eq!(upstream_media_url(path).unwrap(), url);
    }
    assert_eq!(upstream_media_url("/i.redd.it/%E6%97.png"), None);
}

#[test]
fn media_keeps_its_type_and_anything_else_is_a_download() {
    for (sent, kept) in [
        ("image/webp", "image/webp"),
        ("Video/MP4; codecs=avc1", "video/mp4"),
        ("application/dash+xml", "application/dash+xml"),
        ("application/x-mpegurl", "application/x-mpegurl"),
    ] {
        assert_eq!(media_content_type(Some(sent)), kept);
    }
    for sent in [Some("text/html"), Some("application/javascript"), Some("image/"), Some(""), None] {
        assert_eq!(media_content_type(sent), "application/octet-stream");
    }
}

/// The proxy alone, on a port of its own.
struct Proxy {
    web: Web,
    url: String,
    http: reqwest::Client,
    cache: TempDir,
}

impl Proxy {
    async fn start(mode: Mode) -> Proxy {
        let web = Web::start(|_| image()).await;
        logged("warn");
        let cache = TempDir::new("media-cache");
        // The default folder sits under ~/.local outside Docker.
        let proxy = Arc::new(MediaProxy::new(mode, cache.path().join(".local/media-cache")));
        let router = axum::Router::new().fallback(move |request: axum::extract::Request| {
            let proxy = proxy.clone();
            async move {
                let path = request.uri().path_and_query().unwrap().as_str().strip_prefix(PREFIX).unwrap();
                proxy.serve(request.method(), path, request.headers()).await
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}{PREFIX}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await });
        Proxy { web, url, http: browser().build().unwrap(), cache }
    }

    fn ask(&self, path: &str) -> reqwest::RequestBuilder {
        self.http.get(format!("{}{path}", self.url))
    }

    async fn get(&self, path: &str) -> Page {
        Page::read(self.ask(path)).await
    }

    async fn get_with(&self, path: &str, headers: &[(&str, &str)]) -> Page {
        let request = headers.iter().fold(self.ask(path), |request, (name, value)| request.header(*name, *value));
        Page::read(request).await
    }

    /// The one request Reddit got.
    #[track_caller]
    fn sent(&self) -> Sent {
        let mut sent = self.web.sent();
        assert_eq!(sent.len(), 1);
        sent.remove(0)
    }

    /// Where the disk keeps this file.
    fn cached(&self, url: &str) -> PathBuf {
        let key = hex(&sha256(url.as_bytes()));
        self.cache.path().join(".local/media-cache").join(&key[..2]).join(key)
    }
}

fn image() -> Reply {
    Reply::new(200, IMAGE).header("content-type", "image/png")
}

/// An image whose connection drops after this much of it.
fn broken_image(sent: &'static [u8]) -> Reply {
    Reply::new(200, sent).header("content-type", "image/png").header("content-length", "16").breaking()
}

#[tokio::test]
async fn stream_passes_a_file_on_with_reddits_caching_and_nothing_of_the_readers() {
    let proxy = Proxy::start(Mode::Stream).await;
    proxy.web.answer(|_| {
        let kept = image().header("cache-control", "public, max-age=604800").header("etag", "\"abc\"");
        kept.header("set-cookie", "tracker=1").header("server", "varnish")
    });
    let reader = [("cookie", "auth_token=secret"), ("user-agent", "reader-browser")];
    let page = proxy.get_with("/preview.redd.it/pic.png?width=640&s=sig", &reader).await;
    assert_eq!((page.status, &page.body[..]), (200, IMAGE));
    for (name, value) in [
        ("content-type", Some("image/png")),
        ("content-length", Some("16")),
        ("cache-control", Some("public, max-age=604800")),
        ("etag", Some("\"abc\"")),
        ("set-cookie", None),
        ("server", None),
    ] {
        assert_eq!(page.header(name), value, "{name}");
    }
    assert_has(page.header("content-security-policy").unwrap(), "sandbox");

    let sent = proxy.sent();
    assert_eq!(sent.url.as_str(), "https://preview.redd.it/pic.png?width=640&s=sig");
    assert_eq!((sent.header("cookie"), sent.header("accept")), (None, Some("*/*")));
    assert_has(sent.header("user-agent").unwrap(), "Mozilla/5.0");
}

#[tokio::test]
async fn stream_forwards_byte_ranges_so_video_can_seek() {
    let proxy = Proxy::start(Mode::Stream).await;
    proxy.web.answer(|_| {
        let part = Reply::new(206, &IMAGE[..4]).header("content-type", "video/mp4");
        part.header("content-range", "bytes 0-3/16").header("accept-ranges", "bytes")
    });
    let range = [("range", "bytes=0-3"), ("if-range", "\"abc\"")];
    let page = proxy.get_with("/v.redd.it/clip/DASH_240.mp4", &range).await;
    assert_eq!((page.status, &page.body[..]), (206, &IMAGE[..4]));
    assert_eq!((page.header("content-range"), page.header("accept-ranges")), (Some("bytes 0-3/16"), Some("bytes")));
    let sent = proxy.sent();
    assert_eq!((sent.header("range"), sent.header("if-range")), (Some("bytes=0-3"), Some("\"abc\"")));
}

#[tokio::test]
async fn stream_passes_on_revalidation_and_empty_files() {
    let proxy = Proxy::start(Mode::Stream).await;
    proxy.web.answer(|_| Reply::new(304, "").header("etag", "\"abc\"").header("cache-control", "public, max-age=60"));
    let unchanged = proxy.get_with("/i.redd.it/pic.png", &[("if-none-match", "\"abc\"")]).await;
    assert_eq!((unchanged.status, unchanged.header("etag")), (304, Some("\"abc\"")));
    assert_eq!(proxy.sent().header("if-none-match"), Some("\"abc\""));

    proxy.web.answer(|_| Reply::new(200, "").header("content-type", "image/png"));
    let empty = proxy.get("/i.redd.it/empty.png").await;
    assert_eq!((empty.status, empty.body.len()), (200, 0));
}

#[tokio::test]
async fn stream_answers_head_without_a_body() {
    let proxy = Proxy::start(Mode::Stream).await;
    let page = Page::read(proxy.http.head(format!("{}/i.redd.it/pic.png", proxy.url))).await;
    assert_eq!((page.status, page.header("content-length"), page.body.len()), (200, Some("16"), 0));
    assert_eq!(proxy.sent().method, "HEAD");
}

#[tokio::test]
async fn stream_sends_a_page_from_reddit_as_a_download() {
    let proxy = Proxy::start(Mode::Stream).await;
    proxy.web.answer(|_| Reply::html("<script>alert(1)</script>"));
    let page = proxy.get("/i.redd.it/pic.png").await;
    assert_eq!(page.header("content-type"), Some("application/octet-stream"));
}

#[tokio::test]
async fn stream_passes_on_reddits_errors_without_its_error_pages() {
    let proxy = Proxy::start(Mode::Stream).await;
    for (reply, status) in [
        (Reply::new(404, "<html>gone</html>"), 404),
        (Reply::new(503, "busy"), 502),
        (Reply::failed("connect ECONNREFUSED"), 502),
    ] {
        proxy.web.answer(move |_| reply.clone());
        let page = proxy.get("/i.redd.it/gone.png").await;
        assert_eq!((page.status, page.text()), (status, ""));
    }
}

#[tokio::test]
async fn stream_follows_redirects_only_to_reddits_other_media_hosts() {
    let proxy = Proxy::start(Mode::Stream).await;
    for (status, location, expected) in [
        (302, "/other.png?s=1", Some("/proxy/i.redd.it/other.png?s=1")),
        (301, "https://preview.redd.it/x.png", Some("/proxy/preview.redd.it/x.png")),
        (302, "https://www.reddit.com/media?url=x", None),
    ] {
        proxy.web.answer(move |_| Reply::redirect(status, location));
        let page = proxy.get("/i.redd.it/moved.png").await;
        assert_eq!(page.header("location"), expected);
        assert_eq!(page.status, if expected.is_some() { status } else { 502 });
    }
}

#[tokio::test]
async fn other_hosts_and_methods_are_refused_without_asking_reddit() {
    let proxy = Proxy::start(Mode::Stream).await;
    for path in ["/example.com/x.png", "//example.com/x.png", "/i.redd.it"] {
        assert_eq!(proxy.get(path).await.status, 404, "{path}");
    }
    let post = Page::read(proxy.http.request(Method::POST, format!("{}/i.redd.it/x.png", proxy.url))).await;
    assert_eq!((post.status, post.header("allow")), (405, Some("GET, HEAD")));
    assert!(proxy.web.sent().is_empty());
}

#[tokio::test]
async fn stream_cuts_the_reader_off_when_reddits_connection_drops_and_goes_on_serving() {
    let proxy = Proxy::start(Mode::Stream).await;
    proxy.web.answer(|_| broken_image(&IMAGE[..4]));
    let midway = proxy.ask("/i.redd.it/midway.png").send().await.unwrap();
    assert_eq!(midway.status(), 200);
    assert!(midway.bytes().await.is_err());

    // Not an empty 200 that a browser would keep under Reddit's caching headers.
    proxy.web.answer(|_| broken_image(b"").header("cache-control", "public, max-age=60"));
    let early = proxy.get("/i.redd.it/early.png").await;
    assert_eq!((early.status, early.header("cache-control")), (502, None));

    proxy.web.answer(|_| image());
    assert_eq!(proxy.get("/i.redd.it/fine.png").await.status, 200);
}

const LATER: &str = "Thu, 31 Dec 2037 23:59:59 GMT";

#[tokio::test]
async fn disk_downloads_a_file_once_and_serves_the_copy() {
    let proxy = Proxy::start(Mode::Disk).await;
    proxy.web.answer(|_| image().header("expires", LATER).header("content-type", "image/webp"));
    for _ in 0..2 {
        let page = proxy.get("/preview.redd.it/pic.png?width=640&s=sig").await;
        assert_eq!((page.status, &page.body[..]), (200, IMAGE));
        assert_eq!((page.header("content-type"), page.header("expires")), (Some("image/webp"), Some(LATER)));
        // No max-age=0 to override Reddit's Expires.
        assert_eq!(page.header("cache-control"), None);
        assert_has(page.header("content-security-policy").unwrap(), "sandbox");
    }
    proxy.sent();
    let file = proxy.cached("https://preview.redd.it/pic.png?width=640&s=sig");
    assert_eq!(std::fs::read(&file).unwrap(), IMAGE);
    let details: Value = serde_json::from_slice(&std::fs::read(file.with_extension("json")).unwrap()).unwrap();
    assert_eq!(details, json!({ "type": "image/webp", "cacheControl": null, "expires": LATER }));
}

#[tokio::test]
async fn disk_answers_byte_ranges_and_revalidation_from_the_copy() {
    let proxy = Proxy::start(Mode::Disk).await;
    let caching = "public, max-age=1209600";
    proxy.web.answer(move |_| image().header("content-type", "video/mp4").header("cache-control", caching));
    let clip = "/v.redd.it/clip/DASH_240.mp4";
    let range = proxy.get_with(clip, &[("range", "bytes=2-5")]).await;
    assert_eq!((range.status, &range.body[..]), (206, &IMAGE[2..6]));
    assert_eq!((range.header("content-range"), range.header("cache-control")), (Some("bytes 2-5/16"), Some(caching)));
    let revalidated = proxy.get_with(clip, &[("if-none-match", range.header("etag").unwrap())]).await;
    assert_eq!(revalidated.status, 304);
    assert_eq!(proxy.sent().header("range"), None);
}

#[tokio::test]
async fn disk_shares_one_download_between_readers_who_ask_at_once() {
    let proxy = Proxy::start(Mode::Disk).await;
    proxy.web.answer(|_| image().after(Duration::from_millis(50)));
    let ask = || proxy.get("/i.redd.it/popular.png");
    let pages = tokio::join!(ask(), ask(), ask());
    assert_eq!((pages.0.status, pages.1.status, pages.2.status), (200, 200, 200));
    proxy.sent();
}

#[tokio::test]
async fn disk_keeps_nothing_of_a_download_that_breaks_and_tries_again() {
    let proxy = Proxy::start(Mode::Disk).await;
    let file = proxy.cached("https://i.redd.it/flaky.png");
    let kept = || {
        let files = std::fs::read_dir(file.parent().unwrap()).unwrap();
        let mut names: Vec<_> = files.map(|file| file.unwrap().path()).collect();
        names.sort();
        names
    };
    proxy.web.answer(|_| broken_image(&IMAGE[..4]));
    assert_eq!(proxy.get("/i.redd.it/flaky.png").await.status, 502);
    assert!(kept().is_empty());

    proxy.web.answer(|_| image());
    let retry = proxy.get("/i.redd.it/flaky.png").await;
    assert_eq!((retry.status, &retry.body[..]), (200, IMAGE));
    assert_eq!(kept(), [file.clone(), file.with_extension("json")]);
}

#[tokio::test]
async fn disk_keeps_nothing_when_reddit_does_not_send_the_file() {
    let proxy = Proxy::start(Mode::Disk).await;
    proxy.web.answer(|_| Reply::new(404, "gone"));
    for _ in 0..2 {
        assert_eq!(proxy.get("/i.redd.it/gone.png").await.status, 404);
    }
    assert_eq!(proxy.web.sent().len(), 2);
    assert!(!proxy.cached("https://i.redd.it/gone.png").exists());
}

/// Puts a file in the cache that was written this long ago.
fn write_aged(cache: &TempDir, name: &str, age: Duration) -> PathBuf {
    let path = cache.write(name, "saved");
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(SystemTime::now() - age).unwrap();
    path
}

#[test]
fn a_sweep_deletes_only_the_proxys_own_files_once_they_are_too_old() {
    let cache = TempDir::new("sweep");
    let name = |letter: &str| letter.repeat(64);
    let old = [
        format!("ab/{}", name("a")),
        format!("ab/{}.json", name("a")),
        format!("ab/{}.0b8f3c1e-52a7-4a0d-9d57-3f1f0a6e2c44.tmp", name("c")),
    ];
    let old = old.map(|name| write_aged(&cache, &name, HOUR * 3));
    let kept = [
        write_aged(&cache, &format!("ab/{}", name("b")), Duration::ZERO),
        write_aged(&cache, "ab/notes.txt", HOUR * 3),
        write_aged(&cache, &format!("backups/{}", name("d")), HOUR * 3),
    ];
    assert_eq!(sweep(cache.path(), HOUR * 2, SystemTime::now()).unwrap(), 3);
    assert!(!old.iter().any(|file| file.exists()));
    assert!(kept.iter().all(|file| file.exists()));
    assert_eq!(sweep(&cache.path().join("missing"), HOUR, SystemTime::now()).unwrap(), 0);
}

#[tokio::test]
async fn sweeps_start_at_once_unless_files_are_kept() {
    let cache = TempDir::new("schedule");
    let old = write_aged(&cache, &format!("ab/{}", "e".repeat(64)), HOUR * 2);
    assert!(schedule_sweeps(cache.path().into(), 0.0).is_none());
    assert!(schedule_sweeps(cache.path().into(), 1.0).is_some());
    wait_until("the old file goes", || !old.exists()).await;
}

#[tokio::test]
async fn a_file_that_cannot_be_removed_is_logged_and_the_others_still_go() {
    use std::os::unix::fs::PermissionsExt;
    let cache = TempDir::new("schedule");
    let stuck = write_aged(&cache, &format!("ab/{}", "e".repeat(64)), HOUR * 2);
    let removable = write_aged(&cache, &format!("cd/{}", "f".repeat(64)), HOUR * 2);
    let folder = stuck.parent().unwrap();
    let allow = |mode: u32| std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
    allow(0o555);
    // Root may delete files from any folder.
    let is_root = std::fs::write(folder.join("probe"), "").is_ok();
    let mut warnings = logged("warn");
    schedule_sweeps(cache.path().into(), 1.0);
    if !is_root {
        wait_until("the sweep warns", || {
            warnings.extend(logged("warn"));
            !warnings.is_empty()
        })
        .await;
    }
    allow(0o755);
    if !is_root {
        assert_eq!(warnings, [json!(["Media cache sweep failed: Permission denied (os error 13)"])]);
        assert!(stuck.exists() && !removable.exists());
    }
}
