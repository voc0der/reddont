const { describe, expect, test } = require("bun:test");
const pug = require("pug");
const { localRedditPath, localizeRedditLinks } = require("./redditLinks");

describe("localRedditPath", () => {
	test("maps posts and comments on any Reddit host to reddont's routes", () => {
		for (const [href, path] of [
			["https://www.reddit.com/r/LocalLLaMA/comments/1tjmvx6/heretic/", "/comments/1tjmvx6"],
			["https://old.reddit.com/r/test/comments/abc123/", "/comments/abc123"],
			["https://reddit.com/r/test/comments/abc123?utm_source=share", "/comments/abc123"],
			["https://np.reddit.com/r/test/comments/abc123/title/def456/?context=3", "/comments/abc123/comment/def456"],
			["https://www.reddit.com/r/test/comments/abc123/comment/def456/", "/comments/abc123/comment/def456"],
			["https://www.reddit.com/comments/abc123", "/comments/abc123"],
			["https://www.reddit.com/user/someone/comments/abc123/title/", "/comments/abc123"],
			["https://redd.it/abc123", "/comments/abc123"],
			["/r/test/comments/abc123/title/def456/", "/comments/abc123/comment/def456"],
		]) {
			expect(localRedditPath(href)).toBe(path);
		}
	});

	test("maps share links and communities", () => {
		expect(localRedditPath("https://www.reddit.com/r/LocalLLaMA/s/ktsZE4emLw")).toBe("/r/LocalLLaMA/s/ktsZE4emLw");
		expect(localRedditPath("https://www.reddit.com/r/LocalLLaMA/")).toBe("/r/LocalLLaMA");
		expect(localRedditPath("https://old.reddit.com/r/pics+aww")).toBe("/r/pics+aww");
		expect(localRedditPath("/r/test")).toBe("/r/test");
	});

	test("leaves other links alone", () => {
		for (const href of [
			"https://example.com/r/test/comments/abc123/",
			"https://notreddit.com/r/test/comments/abc123/",
			"https://www.reddit.com.example.com/r/test/comments/abc123/",
			"//example.com/r/test/comments/abc123/",
			"https://i.redd.it/photo.jpg",
			"https://www.reddit.com/user/someone",
			"https://www.reddit.com/r/test/wiki/index",
			"https://www.reddit.com/r/test/top/",
			"/u/someone",
			"#anchor",
			"javascript:alert(1)",
			"mailto:someone@example.com",
			// Not a URL at all.
			"https://[reddit.com/r/test",
		]) {
			expect(localRedditPath(href)).toBeNull();
		}
	});
});

describe("localizeRedditLinks", () => {
	test("rewrites only the href of links to Reddit", () => {
		const html =
			'<div class="md"><p>See <a href="https://www.reddit.com/r/test/comments/abc123/title/?a=1&amp;b=2">this thread</a>, ' +
			'<a rel="nofollow" href="https://www.reddit.com/r/LocalLLaMA/s/ktsZE4emLw">https://www.reddit.com/r/LocalLLaMA/s/ktsZE4emLw</a> ' +
			'and <a href="https://example.com/">elsewhere</a>.</p></div>';

		expect(localizeRedditLinks(html)).toBe(
			'<div class="md"><p>See <a href="/comments/abc123">this thread</a>, ' +
				'<a rel="nofollow" href="/r/LocalLLaMA/s/ktsZE4emLw">https://www.reddit.com/r/LocalLLaMA/s/ktsZE4emLw</a> ' +
				'and <a href="https://example.com/">elsewhere</a>.</p></div>',
		);
	});

	test("passes through HTML without links and missing bodies", () => {
		expect(localizeRedditLinks("<p>reddit.com/r/test</p>")).toBe("<p>reddit.com/r/test</p>");
		expect(localizeRedditLinks(null)).toBeNull();
	});

	test("comments render their Reddit links as reddont links", () => {
		const html = pug.renderFile("src/views/comments_fragment.pug", {
			comments: [
				{
					kind: "t1",
					data: {
						id: "def456",
						author: "someone",
						created: 1780000000,
						edited: false,
						ups: 1,
						body_html: '<div class="md"><p><a href="https://www.reddit.com/r/test/comments/abc123/title/">a post</a></p></div>',
						permalink: "/r/test/comments/xyz789/title/def456/",
						replies: "",
					},
				},
			],
			parent_id: "xyz789",
			localizeRedditLinks,
		});

		expect(html).toContain('<a href="/comments/abc123">a post</a>');
	});
});
