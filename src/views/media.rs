//! What a post holds (an image, a gallery, a video, a link or text) and where
//! its pictures load from.
use super::Page;
use super::format::decode_entities;
use crate::js::{Json, NULL, number, show, to_fixed, truthy};
use crate::media_proxy::proxied_media_url;
use crate::utils::reddit_links::localize_reddit_links;
use regex::{Captures, Regex};
use serde_json::Value;
use std::sync::LazyLock;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is valid")
}

static IMAGE_FILE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\.(png|jpg|jpeg|gif|webp|bmp|tiff|svg)$"));
static WEB_URL: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?i)https?://"));
static WHOLE_WEB_URL: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?i)https?://\S+$"));
static REDDIT_URL: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?i)https?://([a-z0-9-]+\.)*reddit\.com/"));
static SAFE_IMAGE_URL: LazyLock<Regex> = LazyLock::new(|| regex(r#"^(?i)https://[^\s"'()\\]+$"#));
static IMAGE_LINK: LazyLock<Regex> = LazyLock::new(|| {
    regex(r#"<a href="(https?://(?:preview\.redd\.it|i\.redd\.it|i\.imgur\.com)[^"\r\n]*)">([^<]*)</a>"#)
});

/// The post itself, or the one it crossposts.
pub fn post_data(post: &Value) -> &Value {
    post.items("crosspost_parent_list").first().unwrap_or(post)
}

pub fn is_media(post: &Value) -> bool {
    let post = post_data(post);
    is_image(post) || is_gallery(post) || is_video(post)
}

pub fn is_text(post: &Value) -> bool {
    let post = post_data(post);
    post.at("is_self") == true || post.at("post_hint") == "self"
}

pub fn self_text(post: &Value) -> Option<&str> {
    post_data(post).text("selftext_html")
}

fn gallery(post: &Value) -> &[Value] {
    post.at("gallery_data").items("items")
}

pub fn is_gallery(post: &Value) -> bool {
    let post = post_data(post);
    // Without items there is nothing to show, so render it as a plain post.
    post.at("is_gallery") == true && !gallery(post).is_empty()
}

pub fn is_image(post: &Value) -> bool {
    let post = post_data(post);
    let has_thumbnail = post.text("thumbnail").is_some_and(|thumbnail| !matches!(thumbnail, "self" | "default"));
    (post.at("post_hint") == "image" && has_thumbnail) || post.text("url").is_some_and(|url| IMAGE_FILE.is_match(url))
}

pub fn is_video(post: &Value) -> bool {
    post_data(post).at("post_hint") == "hosted:video"
}

pub fn is_link(post: &Value) -> bool {
    let post = post_data(post);
    if post.at("post_hint") == "link" {
        return true;
    }
    // Reddit often omits post_hint entirely, commonly on the link posts that
    // have no thumbnail. Fall back to treating any off-site url as a link so
    // those posts still get a preview and an external-link action.
    if is_text(post) || is_media(post) {
        return false;
    }
    let url = post.text("url").unwrap_or("");
    WEB_URL.is_match(url) && !REDDIT_URL.is_match(url)
}

pub fn has_thumbnail(post: &Value) -> bool {
    post_data(post).text("thumbnail").is_some_and(|thumbnail| WEB_URL.is_match(thumbnail))
}

pub struct GalleryItem {
    pub url: String,
    pub number: usize,
    pub total: usize,
}

pub fn gallery_items(post: &Value) -> Vec<GalleryItem> {
    let post = post_data(post);
    let items = gallery(post);
    let item = |(index, item): (usize, &Value)| {
        let id = show(item.at("media_id"));
        // Reddit can leave a gallery item out of media_metadata; its
        // extension doesn't matter then.
        let meta = post.at("media_metadata").at(&id);
        let kind = meta.text("m").filter(|_| meta.at("status") == "valid");
        let extension = kind.map_or("jpg", |kind| kind.strip_prefix("image/").unwrap_or(kind));
        GalleryItem { url: format!("https://i.redd.it/{id}.{extension}"), number: index + 1, total: items.len() }
    };
    items.iter().enumerate().map(item).collect()
}

/// One of Reddit's smaller copies of an image.
struct Copy {
    url: String,
    width: f64,
}

fn first<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if truthy(a) { a } else { b }
}

/// Copies from a post's preview, or a gallery image's metadata, narrowest
/// first.
fn image_sizes<'a>(images: impl IntoIterator<Item = &'a Value>) -> Vec<Copy> {
    let mut sizes: Vec<Copy> = images
        .into_iter()
        .map(|image| Copy {
            url: decode_entities(&show(first(image.at("url"), image.at("u")))),
            width: number(first(image.at("width"), image.at("x"))),
        })
        .filter(|image| WHOLE_WEB_URL.is_match(&image.url) && image.width > 0.0)
        .collect();
    sizes.sort_by(|a, b| a.width.total_cmp(&b.width));
    sizes
}

/// The narrowest copy at least `width` pixels wide, or else the widest.
fn at_least(sizes: &[Copy], width: f64) -> Option<&Copy> {
    sizes.iter().find(|image| image.width >= width).or(sizes.last())
}

fn preview(post: &Value) -> &Value {
    post.at("preview").items("images").first().unwrap_or(&NULL)
}

/// A listing thumbnail's attributes.
#[derive(Default)]
pub struct Thumbnail {
    pub src: Option<String>,
    pub srcset: Option<String>,
    pub sizes: Option<&'static str>,
}

impl Thumbnail {
    pub fn of(src: &str) -> Self {
        Thumbnail { src: Some(src.into()), ..Thumbnail::default() }
    }
}

pub struct Video {
    pub hls: String,
    pub dash: String,
    pub fallback: String,
    pub scrubber: String,
    pub poster: String,
}

impl Video {
    /// What plays without a script: the plain file, or else the low-resolution
    /// one.
    pub fn source(&self) -> Option<&str> {
        [&self.fallback, &self.scrubber].into_iter().map(String::as_str).find(|url| !url.is_empty())
    }
}

impl Page {
    /// Where the page loads a piece of Reddit's media from. With MEDIA_PROXY on
    /// that's reddont's /proxy route; otherwise the URL stays as Reddit sent it.
    pub fn media_url(&self, url: &str) -> String {
        if self.proxy_media { proxied_media_url(url) } else { url.to_string() }
    }

    /// reddit serves one of eight default snoo avatars to accounts without a
    /// custom one; pick one deterministically per author.
    pub fn default_avatar(&self, name: &str) -> String {
        let hash = name.encode_utf16().fold(0u32, |hash, unit| hash.wrapping_mul(31).wrapping_add(u32::from(unit)));
        self.media_url(&format!("https://www.redditstatic.com/avatars/defaults/v2/avatar_default_{}.png", hash % 8))
    }

    /// An image address that can go in a style as it is.
    pub fn safe_image_url(&self, url: &Value) -> Option<String> {
        let url = decode_entities(url.as_str()?);
        SAFE_IMAGE_URL.is_match(&url).then(|| self.media_url(&url))
    }

    /// Community icon from an about.json record or a listing's sr_detail.
    pub fn community_icon(&self, community: &Value) -> Option<String> {
        self.safe_image_url(community.at("community_icon")).or_else(|| self.safe_image_url(community.at("icon_img")))
    }

    pub fn thumbnail(&self, post: &Value, high_res: bool, show_nsfw: bool) -> Option<String> {
        let post = post_data(post);
        if post.is("over_18") && !show_nsfw {
            return Some("/nsfw.svg".into());
        }
        let thumbnail = post.at("thumbnail");
        if thumbnail == "spoiler" {
            return Some("/spoiler.svg".into());
        }
        if thumbnail == "image" || thumbnail == "" {
            return post.at("url").as_str().map(|url| self.media_url(url));
        }
        // Previews are much sharper than the 70 or 140 pixel thumbnail.
        if high_res {
            let preview = preview(post);
            let best = preview.items("resolutions").last().unwrap_or(preview.at("source"));
            if let Some(url) = best.text("url") {
                return Some(self.media_url(&url.replace("&amp;", "&")));
            }
        }
        thumbnail.as_str().map(|url| self.media_url(url))
    }

    /// Reddit has each image at several widths; srcset offers those a thumbnail
    /// can use, and the browser takes the one that fills its box at the
    /// screen's pixel density: 70px wide on desktop, and on phones a 114 by 88
    /// box that a wide image fills by its height. Without high resolution, the
    /// smallest that isn't blurry on an ordinary screen.
    pub fn thumbnail_image(&self, post: &Value, high_res: bool, show_nsfw: bool) -> Thumbnail {
        let data = post_data(post);
        let is_gallery = is_gallery(post);
        let fallback = if is_gallery {
            gallery_items(post).first().map(|item| self.media_url(&item.url))
        } else {
            self.thumbnail(post, high_res, show_nsfw)
        };
        if matches!(fallback.as_deref(), Some("/nsfw.svg" | "/spoiler.svg")) {
            return Thumbnail { src: fallback, ..Thumbnail::default() };
        }
        let copies = if is_gallery {
            let id = show(gallery(data).first().unwrap_or(&NULL).at("media_id"));
            data.at("media_metadata").at(&id).items("p")
        } else {
            preview(data).items("resolutions")
        };
        let sizes = image_sizes(copies);
        let (Some(largest), Some(standard), Some(small)) =
            (at_least(&sizes, 640.0), at_least(&sizes, 216.0), at_least(&sizes, 140.0))
        else {
            return Thumbnail { src: fallback, ..Thumbnail::default() };
        };
        if !high_res {
            let own = data.text("thumbnail").filter(|thumbnail| WEB_URL.is_match(thumbnail));
            return Thumbnail { src: Some(self.media_url(own.unwrap_or(&small.url))), ..Thumbnail::default() };
        }
        let offered: Vec<String> = sizes
            .iter()
            .filter(|image| image.width <= largest.width)
            .map(|image| format!("{} {}w", self.media_url(&image.url), image.width))
            .collect();
        let several = offered.len() > 1;
        Thumbnail {
            src: Some(self.media_url(&standard.url)),
            srcset: several.then(|| offered.join(", ")),
            sizes: several.then_some("(max-width: 767px) 160px, 70px"),
        }
    }

    pub fn video(&self, post: &Value) -> Video {
        let video = post_data(post).at("secure_media").at("reddit_video");
        // Video URLs have querystring separators that are HTML-encoded.
        let url = |name| video.text(name).map(|url| self.media_url(&url.replace("&amp;", "&"))).unwrap_or_default();
        Video {
            hls: url("hls_url"),
            dash: url("dash_url"),
            fallback: url("fallback_url"),
            scrubber: url("scrubber_media_url"),
            poster: self.video_poster(post, 1080.0),
        }
    }

    /// A video's still image, at least `width` pixels wide where Reddit has
    /// one.
    pub fn video_poster(&self, post: &Value, width: f64) -> String {
        let image = preview(post_data(post));
        let source = Some(image.at("source")).filter(|source| truthy(source));
        let sizes = image_sizes(image.items("resolutions").iter().chain(source));
        at_least(&sizes, width).map(|image| self.media_url(&image.url)).unwrap_or_default()
    }

    /// Inline custom properties for the mobile media frame. Like reddit,
    /// portrait media is letterboxed into a square over a blurred copy of
    /// itself.
    pub fn media_frame(&self, post: &Value, with_backdrop: bool) -> Option<String> {
        let post = post_data(post);
        let size = |of: &Value, width: &str, height: &str| (number(of.at(width)), number(of.at(height)));
        let video = post.at("secure_media").at("reddit_video");
        let (mut width, mut height) = size(video, "width", "height");
        if width == 0.0 || height == 0.0 {
            (width, height) = (0.0, 0.0);
        }
        let mut backdrop = None;
        let image = preview(post);
        if image.is("source") {
            if width == 0.0 {
                (width, height) = size(image.at("source"), "width", "height");
            }
            let small = image.items("resolutions").first().unwrap_or(image.at("source"));
            backdrop = self.safe_image_url(small.at("url"));
        }
        if let (true, Some(item)) = (width == 0.0 || width.is_nan(), gallery(post).first()) {
            let meta = post.at("media_metadata").at(&show(item.at("media_id")));
            if meta.is("s") {
                (width, height) = size(meta.at("s"), "x", "y");
            }
            if let Some(small) = meta.items("p").first() {
                backdrop = self.safe_image_url(small.at("u"));
            }
        }
        let mut style = String::new();
        if width > 0.0 && height > 0.0 {
            style.push_str(&format!("--media-ratio:{};", to_fixed((width / height).max(1.0), 4)));
        }
        if let Some(backdrop) = backdrop.filter(|_| with_backdrop) {
            style.push_str(&format!("--media-backdrop:url(\"{backdrop}\");"));
        }
        Some(style).filter(|style| !style.is_empty())
    }

    /// Reddit's HTML as pages show it: links to Reddit open here, and a link
    /// that only names an image shows the image.
    pub fn reddit_html(&self, html: &str) -> String {
        let html = localize_reddit_links(html);
        IMAGE_LINK
            .replace_all(&html, |link: &Captures| {
                if !link[2].is_empty() && link[2] != link[1] {
                    return link[0].to_string();
                }
                let url = self.media_url(&link[1]);
                format!(r#"<a href="{url}"><img class="inline" src="{url}" loading="lazy" decoding="async"></a>"#)
            })
            .into_owned()
    }
}
