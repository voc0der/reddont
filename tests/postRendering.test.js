const { describe, expect, test } = require("bun:test");
const { render } = require("./render");
const { proxiedMediaUrl } = require("./mediaProxy");

function basePost() {
	return {
		id: "abc123",
		author: "tester",
		created: Math.floor(Date.now() / 1000) - 120,
		subreddit: "test",
		title: "A text post",
		domain: "self.test",
		is_self: true,
		selftext_html: "<p>Hello preview</p>",
		ups: 42,
		num_comments: 7,
		gilded: 0,
		url: "https://www.reddit.com/r/test/comments/abc123/a_text_post/",
		permalink: "/r/test/comments/abc123/a_text_post/",
	};
}

function renderPost(overrides = {}, view = "compact", subreddit, locals = {}) {
	return render("posts-partial", {
		posts: [{ data: { ...basePost(), ...overrides } }],
		currentUrl: `/r/test?view=${view}`,
		query: { view, sort: "hot" },
		subreddit,
		user: { highResThumbnails: 1, showNsfwThumbnails: 0 },
		...locals,
	});
}

describe("compact text posts", () => {
	test("render a discussion link and a separate inline-preview control", () => {
		const html = renderPost();

		expect(html).toContain("self-post-preview");
		expect(html).toContain("self-post-link");
		expect(html).toContain('href="/comments/abc123?');
		expect(html).toContain("self-post-expando");
		expect(html).toContain('aria-controls="abc123"');
		expect(html).toContain('aria-expanded="false"');
		expect(html).toContain('<div class="self-post-body self-text">');
		expect(html).toContain("<p>Hello preview</p>");
	});

	test("keep the discussion link but omit the expando for an empty post", () => {
		const html = renderPost({ selftext_html: null });

		expect(html).toContain("self-post-link");
		expect(html).not.toContain("self-post-expando");
		expect(html).not.toContain("self-post-body");
	});

	test("render text from a crosspost parent while linking to the local post", () => {
		const html = renderPost({
			is_self: false,
			selftext_html: null,
			crosspost_parent_list: [
				{
					is_self: true,
					selftext_html: "<p>Parent preview</p>",
					over_18: true,
					url: "https://www.reddit.com/r/source/comments/parent/source_post/",
				},
			],
		});

		expect(html).toContain("self-post-link");
		expect(html).toContain('href="/comments/abc123?');
		expect(html).toContain("Reveal NSFW text");
		expect(html).toContain('id="preview_text_abc123" hidden');
		expect(html).toContain("<p>Parent preview</p>");
	});

	test("preserve body text on native link posts in card view", () => {
		const html = renderPost(
			{
				is_self: false,
				post_hint: "link",
				domain: "example.com",
				url: "https://example.com/story",
				selftext_html: "<p>Link-post body</p>",
			},
			"card",
		);

		expect(html).toContain("<p>Link-post body</p>");
	});

	test("treat a link post with no post_hint as a link", () => {
		const html = renderPost({
			is_self: false,
			selftext_html: null,
			domain: "bhphotovideo.com",
			url: "https://www.bhphotovideo.com/c/product/1234",
			thumbnail: "default",
		});

		expect(html).toContain("link-preview");
		expect(html).toContain('href="https://www.bhphotovideo.com/c/product/1234"');
		expect(html).toContain("external-action");
	});

	test("do not mistake a reddit-hosted post for an off-site link", () => {
		const html = renderPost();

		expect(html).not.toContain("link-preview");
		expect(html).not.toContain("external-action");
	});

	test("lazy-load inline images in rendered previews", () => {
		const imageUrl = "https://i.redd.it/example.png";
		const html = renderPost({
			selftext_html: `<p><a href="${imageUrl}">${imageUrl}</a></p>`,
		});

		expect(html).toContain('loading="lazy"');
		expect(html).toContain('decoding="async"');
	});

	test("keep an image's link when it has words of its own", () => {
		const link = '<a href="https://i.redd.it/example.png">my <b>photo</b></a>';
		const plain = '<a href="https://i.redd.it/example.png">my photo</a>';
		expect(renderPost({ selftext_html: `<p>${link}${plain}</p>` })).toContain(`${link}${plain}`);
	});
});

describe("desktop listing", () => {
	test("number posts from the page offset and print old reddit scores", () => {
		const html = render("posts-partial", {
			posts: [{ data: { ...basePost(), score: 12403, ups: 12403 } }],
			currentUrl: "/r/test",
			query: { view: "compact", sort: "hot", count: "25" },
			user: { highResThumbnails: 1, showNsfwThumbnails: 0 },
		});

		expect(html).toContain('<span class="rank d-only">26</span>');
		expect(html).toContain('<span class="score">12.4k</span>');
	});

	test("credit the community in mixed feeds and link the comments", () => {
		const html = renderPost({}, "compact", "all");

		expect(html).toContain("submitted <time");
		expect(html).toContain('<a class="author" href="https://www.reddit.com/user/tester">tester</a>');
		expect(html).toContain('to <a class="subreddit" href="/r/test?view=compact">r/test</a>');
		expect(html).toMatch(/<a class="comments" href="\/comments\/abc123\?[^"]*">7 comments<\/a>/);
	});

	test("leave the community out within its own feed", () => {
		const html = renderPost({}, "compact", "test");

		expect(html).not.toContain('class="subreddit"');
	});

	test("give media and text posts an expando button, but not links", () => {
		const text = renderPost();
		const image = renderPost({
			is_self: false,
			post_hint: "image",
			url: "https://i.redd.it/example.png",
			thumbnail: "https://b.thumbs.redditmedia.com/example.jpg",
		});
		const link = renderPost({
			is_self: false,
			post_hint: "link",
			url: "https://example.com/story",
		});

		expect(text).toContain('class="expando-button d-only selftext"');
		expect(image).toContain('class="expando-button d-only image"');
		expect(image).toContain('aria-controls="abc123" aria-expanded="false"');
		expect(link).not.toContain("expando-button");
	});

	test("keep a coloured flair's colour for the desktop label", () => {
		const html = renderPost({
			link_flair_text: "Discussion",
			link_flair_background_color: "#46d160",
			link_flair_text_color: "dark",
		});

		expect(html).toContain(
			'<span class="linkflairlabel d-only is-dark" title="Discussion" style="--flair-color:#46d160">Discussion</span>',
		);
	});

	test("draw a flair in parts, its text and its emoji", () => {
		const emoji = { e: "emoji", a: ":cat:", u: "https://emoji.redditmedia.com/cat.png" };
		const html = renderPost({
			link_flair_type: "richtext",
			link_flair_richtext: [emoji, { e: "text", t: " Q&amp;A" }, { e: "emoji", a: ":x:", u: "javascript:alert(1)" }],
			link_flair_background_color: "#46d160",
			link_flair_text_color: "light",
		});

		expect(html).toContain('<span class="linkflairlabel d-only is-light" title="Q&amp;A" style="--flair-color:#46d160">Q&amp;A</span>');
		expect(html).toContain(
			'<span class="m-flair m-only is-light" style="background-color:#46d160"><img class="m-flair-emoji" src="https://emoji.redditmedia.com/cat.png" alt=":cat:" loading="lazy"> Q&amp;A</span>',
		);
		expect(renderPost({ link_flair_text: "Plain" })).toContain('<span class="linkflairlabel d-only is-plain" title="Plain">Plain</span>');
	});

	test("mark posts that were edited or given awards", () => {
		const twoHoursAgo = Math.floor(Date.now() / 1000) - 7200;
		const html = renderPost({ edited: twoHoursAgo, gilded: 2 }, "card");

		expect(html).toContain("* (last edited 2 hours ago)</span>");
		expect(html).toContain('<span class="gilded-stamp" title="gilded 2 times">★2</span>');
		expect(html).toContain('<span class="action-chip gilded" aria-label="2 awards">2 ☆</span>');
		expect(renderPost({ gilded: 1 })).toContain('<span class="gilded-stamp" title="gilded 1 time">★</span>');
	});
});

function galleryPost(overrides = {}) {
	return {
		is_self: false,
		selftext_html: null,
		is_gallery: true,
		domain: "reddit.com",
		url: "https://www.reddit.com/gallery/abc123",
		thumbnail: "https://b.thumbs.redditmedia.com/gallery.jpg",
		gallery_data: {
			items: [
				{ media_id: "first", id: 1 },
				{ media_id: "second", id: 2 },
			],
		},
		// Reddit can leave a gallery item out of media_metadata (issue #41).
		media_metadata: {
			first: { status: "valid", e: "Image", m: "image/png" },
		},
		...overrides,
	};
}

function renderPostPage(overrides = {}, locals = {}) {
	return render("comments", {
		data: { post: { ...basePost(), ...overrides }, comments: [] },
		isSubbed: false,
		user: { username: "reader", highResThumbnails: 1, showNsfwThumbnails: 0 },
		query: {},
		navSubscriptions: ["test"],
		...locals,
	});
}

describe("links to a post's URL", () => {
	test("keep http and https URLs, and drop any other scheme's href", () => {
		const link = { is_self: false, domain: "example.com", post_hint: "link" };
		for (const html of [renderPost({ ...link, url: "https://example.com/a?b=1" }, "card"), renderPostPage({ ...link, url: "https://example.com/a?b=1" })]) {
			expect(html).toContain('href="https://example.com/a?b=1"');
		}
		for (const url of ["javascript:alert(1)", " JaVa\tScRiPt:alert(1)", "data:text/html,<script>alert(1)</script>", "vbscript:x"]) {
			for (const html of [renderPost({ ...link, url }, "card"), renderPost({ ...link, url }), renderPostPage({ ...link, url })]) {
				expect(html).not.toMatch(/href="\s*(javascript|data|vbscript):/i);
				expect(html).not.toContain("alert(1)\"");
			}
		}
	});
});

describe("gallery posts", () => {
	test("render in a listing when the metadata leaves out an item", () => {
		const html = renderPost(galleryPost());

		expect(html).toContain('src="https://i.redd.it/first.png"');
		expect(html).toContain('src="https://i.redd.it/second.jpg"');
		expect(html).toContain("1 of 2");
	});

	test("render on the post page when the metadata leaves out an item", () => {
		const html = renderPostPage(galleryPost());

		expect(html).toContain('src="https://i.redd.it/first.png"');
		expect(html).toContain('src="https://i.redd.it/second.jpg"');
		expect(html).toContain("1 of 2");
	});

	test("take the frame's shape from the first picture until it loads", () => {
		const html = renderPost(galleryPost({
			media_metadata: { first: { status: "valid", m: "image/png", s: { x: 1600, y: 900 }, p: [{ u: "https://preview.redd.it/first.png?width=108", x: 108 }] } },
		}), "card");
		expect(html).toContain("--media-ratio:1.7778;");
	});

	test("show a gallery with no items as a plain post", () => {
		const empty = { gallery_data: null, media_metadata: null };
		const listing = renderPost(galleryPost(empty));
		const page = renderPostPage(galleryPost(empty));

		expect(listing).not.toContain('class="gallery"');
		expect(listing).not.toContain("expando-button");
		expect(page).not.toContain('class="gallery"');
	});
});

describe("listing thumbnails", () => {
	const WIDTHS = [108, 216, 320, 640, 960, 1080];
	const copies = (id, widths = WIDTHS) => widths.map((width) => ({ url: `https://preview.redd.it/${id}.jpg?width=${width}&amp;s=x`, width, height: width }));
	const image = (extra = {}) => ({
		is_self: false,
		selftext_html: null,
		post_hint: "image",
		domain: "i.redd.it",
		url: "https://i.redd.it/full.jpg",
		thumbnail: "https://b.thumbs.redditmedia.com/small.jpg",
		preview: { images: [{ source: { url: "https://preview.redd.it/full.jpg?s=x", width: 4000, height: 4000 }, resolutions: copies("full") }] },
		...extra,
	});
	const lowRes = { user: { highResThumbnails: 0, showNsfwThumbnails: 0 } };
	// The <img> in the post's thumbnail box, not the one it expands to.
	const thumbnail = (...args) => renderPost(...args).match(/<div class="media-preview[^>]*>(?:<a [^>]*>)?(<img[^>]*>)/)[1];
	const src = (html) => html.match(/ src="([^"]*)"/)[1];
	const offered = (html) => [...(html.match(/ srcset="([^"]*)"/)?.[1] ?? "").matchAll(/width=(\d+)&amp;s=x (\d+)w/g)].map((match) => match.slice(1).map(Number));

	test("offer the copies a thumbnail can use, never the full-size image", () => {
		for (const post of [
			image(),
			image({ thumbnail: "image" }),
			image({ thumbnail: "" }),
			image({ post_hint: "link", url: "https://example.com/story", domain: "example.com" }),
			{ ...galleryPost(), media_metadata: { first: { status: "valid", m: "image/png", p: copies("first").map(({ url, width }) => ({ u: url, x: width })) } } },
		]) {
			const html = thumbnail(post);
			expect(src(html)).toContain("width=216&amp;s=x");
			expect(offered(html)).toEqual([[108, 108], [216, 216], [320, 320], [640, 640]]);
			expect(html).toContain('sizes="(max-width: 767px) 160px, 70px"');
		}
	});

	test("use what there is when Reddit has few copies, or none", () => {
		const only = (widths) => image({ preview: { images: [{ source: { url: "https://preview.redd.it/full.jpg?s=x" }, resolutions: copies("full", widths) }] } });
		expect(offered(thumbnail(only([108, 216])))).toEqual([[108, 108], [216, 216]]);
		expect(src(thumbnail(only([108])))).toContain("width=108");
		expect(thumbnail(only([108]))).not.toContain("srcset");
		expect(src(thumbnail(only([])))).toBe("https://preview.redd.it/full.jpg?s=x");
		expect(src(thumbnail(image({ preview: undefined })))).toBe("https://b.thumbs.redditmedia.com/small.jpg");
		expect(src(thumbnail(galleryPost()))).toBe("https://i.redd.it/first.png");
	});

	test("stay small with high resolution thumbnails off", () => {
		expect(src(thumbnail(image(), "compact", "test", lowRes))).toBe("https://b.thumbs.redditmedia.com/small.jpg");
		const unnamed = thumbnail(image({ thumbnail: "image" }), "compact", "test", lowRes);
		expect(src(unnamed)).toContain("width=216");
		expect(unnamed).not.toContain("srcset");
	});

	test("keep NSFW and spoiler images covered", () => {
		expect(src(thumbnail(image({ over_18: true })))).toBe("/nsfw.svg");
		expect(src(thumbnail(image({ thumbnail: "spoiler", spoiler: true })))).toBe("/spoiler.svg");
		expect(src(thumbnail({ ...galleryPost(), over_18: true }))).toBe("/nsfw.svg");
		expect(src(thumbnail({ ...galleryPost(), spoiler: true }))).toBe("/spoiler.svg");

		// On the post's own page too, whose thumbnail is old reddit's.
		const own = (overrides) => renderPostPage({ ...galleryPost(), ...overrides }).match(/<img src="([^"]*)" alt="">/)[1];
		expect(own({ over_18: true })).toBe("/nsfw.svg");
		expect(own({ spoiler: true })).toBe("/spoiler.svg");
		expect(own({})).toBe("https://i.redd.it/first.png");

		// And in card view, where the image itself would show.
		expect(renderPost(image({ over_18: true }), "card")).toMatch(/<div class="spoiler" id="spoiler_abc123"[^>]*><h2>nsfw<\/h2>/);
		expect(renderPost(image({ spoiler: true }), "card")).toMatch(/<div class="spoiler" id="spoiler_abc123"[^>]*><h2>spoiler<\/h2>/);
	});

	test("open the link from a link post's image on its page", () => {
		const page = renderPostPage(image({ post_hint: "link", url: "https://example.com/story", domain: "example.com" }));
		expect(page).toMatch(/<a href="https:\/\/example\.com\/story" aria-label="Open example\.com"><img src="[^"]+" alt=""><\/a>/);
		// Nothing stands in for media without a picture.
		expect(renderPostPage(galleryPost({ gallery_data: { items: [] }, thumbnail: "" }))).not.toContain('class="link-preview"');
	});

	test("load a video's larger poster only once its post is open", () => {
		const video = image({ post_hint: "hosted:video", url: "https://v.redd.it/clip", secure_media: { reddit_video: { fallback_url: "https://v.redd.it/clip/DASH_720.mp4" } } });
		const player = (view) => renderPost(video, view).match(/<video class="expanded-video"[^>]*>/)[0];
		expect(renderPost(video).match(/<video class="preview-video"[^>]*>/)[0]).toMatch(/ poster="[^"]*width=320&/);
		expect(player("compact")).toMatch(/ data-poster="[^"]*width=1080&/);
		expect(player("compact")).not.toContain(" poster=");
		expect(player("card")).toMatch(/ poster="[^"]*width=1080&/);
		expect(player("card")).not.toContain("data-poster");
		expect(player("compact")).not.toContain("--video-width");
	});
});

describe("with the media proxy on", () => {
	const proxied = { proxyMedia: true };
	// An attribute or style that loads media from one of Reddit's hosts.
	const directMedia =
		/(?:src|poster|data-[a-z-]+)="https?:\/\/[^"]*(?:redd\.it|redditmedia\.com|redditstatic\.com)|url\((?:&quot;|")?https?:\/\/[^)]*(?:redd\.it|redditmedia\.com|redditstatic\.com)/;
	const imagePost = {
		is_self: false,
		selftext_html: null,
		post_hint: "image",
		domain: "i.redd.it",
		url: "https://i.redd.it/example.png",
		thumbnail: "https://b.thumbs.redditmedia.com/example.jpg",
		preview: {
			images: [
				{
					source: { url: "https://preview.redd.it/example.png?width=1080&amp;s=big", width: 1080, height: 720 },
					resolutions: [{ url: "https://preview.redd.it/example.png?width=640&amp;s=small", width: 640, height: 427 }],
				},
			],
		},
	};
	const videoPost = {
		is_self: false,
		selftext_html: null,
		post_hint: "hosted:video",
		is_video: true,
		domain: "v.redd.it",
		url: "https://v.redd.it/clip",
		secure_media: {
			reddit_video: {
				hls_url: "https://v.redd.it/clip/HLSPlaylist.m3u8?a=1&amp;v=1",
				dash_url: "https://v.redd.it/clip/DASHPlaylist.mpd?a=1&amp;v=1",
				fallback_url: "https://v.redd.it/clip/DASH_720.mp4?source=fallback",
				scrubber_media_url: "https://v.redd.it/clip/DASH_96.mp4",
				width: 1280,
				height: 720,
			},
		},
		preview: {
			images: [{ source: { url: "https://external-preview.redd.it/poster.png?width=1280&amp;s=sig", width: 1280, height: 720 }, resolutions: [] }],
		},
	};

	test("load images through reddont but keep the media page's link", () => {
		for (const html of [
			renderPost(imagePost, "compact", "test", proxied),
			renderPost(imagePost, "card", "test", proxied),
			renderPostPage(imagePost, proxied),
		]) {
			expect(html).toContain('src="/proxy/i.redd.it/example.png"');
			expect(html).toContain('href="/media/https://i.redd.it/example.png"');
			expect(html).not.toMatch(directMedia);
		}
		expect(renderPostPage(imagePost, proxied)).toContain('src="/proxy/preview.redd.it/example.png?width=640&amp;s=small"');
		// Off, the same pages still load from Reddit.
		expect(renderPost(imagePost, "card", "test")).toMatch(directMedia);
		expect(renderPostPage(videoPost)).toMatch(directMedia);
	});

	test("load hosted video, its manifests and its poster through reddont", () => {
		for (const html of [renderPost(videoPost, "card", "test", proxied), renderPostPage(videoPost, proxied)]) {
			expect(html).toContain('data-dash-url="/proxy/v.redd.it/clip/DASHPlaylist.mpd?a=1&amp;v=1"');
			expect(html).toContain('data-hls-url="/proxy/v.redd.it/clip/HLSPlaylist.m3u8?a=1&amp;v=1"');
			expect(html).toContain('data-fallback-url="/proxy/v.redd.it/clip/DASH_720.mp4?source=fallback"');
			expect(html).toContain('poster="/proxy/external-preview.redd.it/poster.png?width=1280&amp;s=sig"');
			if (html.includes('class="post"')) expect(html).toContain('style="--video-width:1280;--video-height:720"');
			expect(html).not.toMatch(directMedia);
		}
	});

	test("load galleries, avatars, community icons and inline images through reddont", () => {
		const gallery = renderPost(galleryPost(), "card", "test", proxied);
		expect(gallery).toContain('src="/proxy/i.redd.it/first.png"');
		expect(gallery).toContain('src="/proxy/i.redd.it/second.jpg"');
		expect(gallery).toContain('href="/media/https://i.redd.it/first.png"');
		expect(gallery).toContain('src="/proxy/www.redditstatic.com/avatars/defaults/v2/avatar_default_');
		expect(gallery).not.toMatch(directMedia);
		expect(renderPostPage(galleryPost(), proxied)).not.toMatch(directMedia);

		const icon = "https://styles.redditmedia.com/t5_x/styles/communityIcon_abc.png?width=256&amp;s=sig";
		const mixedFeed = renderPost({ sr_detail: { community_icon: icon } }, "card", "all", proxied);
		expect(mixedFeed).toContain('src="/proxy/styles.redditmedia.com/t5_x/styles/communityIcon_abc.png?width=256&amp;s=sig"');

		const inline = "https://preview.redd.it/inline.png?width=640&amp;s=x";
		const imgur = "https://i.imgur.com/elsewhere.png";
		const text = renderPost({ selftext_html: `<p><a href="${inline}">${inline}</a> <a href="${imgur}">${imgur}</a></p>` }, "compact", "test", proxied);
		expect(text).toContain('<a href="/proxy/preview.redd.it/inline.png?width=640&amp;s=x"><img class="inline" src="/proxy/preview.redd.it/inline.png?width=640&amp;s=x"');
		expect(text).toContain(`<img class="inline" src="${imgur}"`);
	});

	test("show the full-size media page through reddont", () => {
		const image = render("media", { kind: "img", url: "https://i.redd.it/photo.JPG", ...proxied });
		const video = render("media", { kind: "video", url: "https://v.redd.it/clip/DASH_720.mp4", ...proxied });

		expect(image).toContain('<img class="media-maximized" src="/proxy/i.redd.it/photo.JPG"');
		expect(video).toContain('<video class="media-maximized" src="/proxy/v.redd.it/clip/DASH_720.mp4"');
	});
});
