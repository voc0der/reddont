const { describe, expect, test } = require("bun:test");
const { render } = require("./render");

const user = {
	username: "reader",
	themePreference: "res",
	infiniteScroll: 1,
	highResThumbnails: 1,
	showNsfwThumbnails: 0,
};

function comment(id, extra = {}, replies = []) {
	return {
		kind: "t1",
		data: {
			id,
			author: `author_${id}`,
			ups: 3,
			score: 3,
			created: Math.floor(Date.now() / 1000) - 3600,
			edited: false,
			body_html: `<div class="md"><p>body ${id}</p></div>`,
			permalink: `/r/test/comments/post1/title/${id}/`,
			replies: replies.length ? { data: { children: replies } } : "",
			...extra,
		},
	};
}

function renderComments(comments, reader = user, extra = {}) {
	return render("comments", {
		data: {
			post: {
				id: "post1",
				author: "op",
				created: Math.floor(Date.now() / 1000) - 7200,
				subreddit: "test",
				title: "A post",
				domain: "self.test",
				is_self: true,
				ups: 10,
				score: 10,
				num_comments: 4,
				url: "https://www.reddit.com/r/test/comments/post1/a_post/",
				permalink: "/r/test/comments/post1/a_post/",
				...extra,
			},
			comments,
		},
		isSubbed: false,
		user: reader,
		query: {},
		navSubscriptions: ["test", "Other"],
	});
}

function renderFeed(query, currentUrl, extra = {}) {
	return render("index", {
		subreddit: "test",
		posts: {
			after: "t3_next",
			posts: [
				{
					data: {
						id: "abc123",
						author: "tester",
						created: Math.floor(Date.now() / 1000) - 120,
						subreddit: "test",
						title: "A text post",
						domain: "self.test",
						is_self: true,
						ups: 1,
						num_comments: 0,
						url: "https://www.reddit.com/r/test/comments/abc123/a/",
						permalink: "/r/test/comments/abc123/a/",
					},
				},
			],
		},
		about: null,
		recentOnly: false,
		query,
		isMulti: false,
		user,
		isSubbed: false,
		subscribedSubs: [],
		currentUrl,
		navSubscriptions: ["test", "Other"],
		...extra,
	});
}

describe("desktop comments", () => {
	test("badge the submitter and moderators as old reddit does", () => {
		const html = renderComments([
			comment("c1", { is_submitter: true }),
			comment("c2", { distinguished: "moderator" }),
		]);

		expect(html).toContain('class="author submitter"');
		expect(html).toContain('<span class="submitter" title="submitter">S</span>');
		expect(html).toContain('class="author moderator"');
		expect(html).toContain('<span class="moderator" title="moderator">M</span>');
	});

	test("mark comments that were edited or given awards", () => {
		const html = renderComments([comment("c1", { edited: Math.floor(Date.now() / 1000) - 120, gilded: 3 })]);

		expect(html).toContain("* (last edited 2 minutes ago)</span>");
		expect(html).toContain('<span class="m-comment-time">Edited 2m ago</span>');
		expect(html).toContain('<span class="gilded-stamp" title="gilded 3 times">★3</span>');
	});

	test("say how many readers upvoted the post", () => {
		const html = renderComments([], user, { upvote_ratio: 0.974 });
		expect(html).toContain('<span class="number">10</span> <span class="word">points</span> (97% upvoted)');
	});

	test("count every descendant for the collapsed tagline", () => {
		const html = renderComments([
			comment("c1", {}, [
				comment("c2", { parent_id: "t1_c1" }, [comment("c3", { parent_id: "t1_c2" })]),
				{ kind: "more", data: { id: "m1", count: 5, parent_id: "t1_c1" } },
			]),
		]);

		expect(html).toContain('<span class="numchildren">(7 children)</span>');
	});

	// As Reddit sends them for post 1xwv2xs on 2026-11-15. A permalinked
	// comment keeps the reason but comes back with collapsed: false.
	const lowScore = { collapsed: true, collapsed_reason: "comment score below threshold", collapsed_reason_code: "LOW_SCORE", score_hidden: true };

	test("fold the comments Reddit folds, with its reason in the tagline", () => {
		const html = renderComments([
			comment("c1", lowScore, [comment("c2", { parent_id: "t1_c1" })]),
			comment("c3", { ...lowScore, collapsed: false }),
			comment("c4"),
		]);

		expect(html).toContain('<details id="c1">');
		expect(html).toContain('<details id="c2" open>');
		expect(html).toContain('<details id="c3" open>');
		expect(html).toContain('<details id="c4" open>');
		expect(html.match(/<span class="collapsed-reason">comment score below threshold<\/span>/g)).toHaveLength(1);
		expect(html.match(/<span class="m-comment-collapsed-reason">/g)).toHaveLength(1);
	});

	test("open every comment when the reader turns folding off", () => {
		const html = renderComments([comment("c1", lowScore)], { ...user, followRedditCollapse: 0 });

		expect(html).toContain('<details id="c1" open>');
		expect(html).not.toContain("collapsed-reason");
	});

	test("link the permalink, parent, and reddit buttons", () => {
		const html = renderComments([comment("c1", {}, [comment("c2", { parent_id: "t1_c1" })])]);

		expect(html).toContain('<a href="/comments/post1/comment/c2">permalink</a>');
		expect(html).toContain('<a href="#c1">parent</a>');
		expect(html).toContain('<a href="https://www.reddit.com/r/test/comments/post1/title/c2/">reddit</a>');
		expect(html).toContain('onclick="toggleChildComments(this)"');
	});
});

describe("desktop header", () => {
	test("list subscriptions and mark the current page", () => {
		const html = renderFeed({ sort: "new", view: "compact" }, "/r/test");

		expect(html).toContain('<a href="/r/Other?view=compact">Other</a>');
		expect(html).toContain('<a class="selected" href="/r/test?view=compact">test</a>');
		expect(html).toContain('<li class="selected"><a href="/r/test?sort=new&amp;view=compact">new</a></li>');
		expect(html).toContain('<a href="/r/test?sort=new&amp;view=card">show images</a>');
	});

	test("list subscriptions in the my subreddits menu, as RES does", () => {
		const html = renderFeed({ sort: "hot", view: "compact" }, "/r/test");

		expect(html).toContain('placeholder="Filter subreddits..."');
		expect(html).toContain('<a class="sr-list-all" href="/subs?view=compact">View all »</a>');
		expect(html).toContain(
			'<tr data-sub="other"><td><a href="/r/Other?view=compact">Other</a></td><td class="sr-visited">N/A</td></tr>',
		);
	});

	test("say so when there are no subscriptions", () => {
		const html = renderFeed({ sort: "hot", view: "compact" }, "/r/test", { navSubscriptions: [] });

		expect(html).toContain('<td class="sr-list-empty" colspan="2">no subscriptions yet</td>');
	});

	test("count community and comment pages as visits, but not home", () => {
		const home = renderFeed({ sort: "hot", view: "compact" }, "/", {
			subreddit: "test+Other",
			isMulti: true,
			isHomePage: true,
		});

		expect(renderFeed({ sort: "hot", view: "compact" }, "/r/test")).toContain(
			'<div class="d-only" id="sr-header-area" data-subreddit="test">',
		);
		expect(renderComments([])).toContain('<div class="d-only" id="sr-header-area" data-subreddit="test">');
		expect(home).toContain('<div class="d-only" id="sr-header-area">');
		expect(home).toContain('data-subreddit="home"');
	});
});

describe("feed paging", () => {
	test("offers only hour, day and week feed ranges and defaults to week", () => {
		const html = renderFeed({ sort: "top", view: "compact" }, "/r/all", { subreddit: "all", recentOnly: true });
		const menu = html.match(/<div class="menuarea d-only">[\s\S]*?<div id="posts-container"/)[0];
		expect(menu).toContain("<summary>past week</summary>");
		for (const range of ["hour", "day", "week"]) expect(menu).toContain(`&amp;t=${range}`);
		for (const range of ["month", "year", "all"]) {
			expect(menu).not.toContain(`&amp;t=${range}`);
			expect(html).not.toContain(`top ${range}</a>`);
		}
		expect(html).toContain('href="/r/all?sort=controversial&amp;view=compact"');
	});

	test("restores historical ranges for communities and defaults to all time", () => {
		const html = renderFeed({ sort: "top", view: "compact" }, "/r/test");
		const menu = html.match(/<div class="menuarea d-only">[\s\S]*?<div id="posts-container"/)[0];
		expect(menu).toContain("<summary>all time</summary>");
		for (const t of ["hour", "day", "week", "month", "year", "all"]) expect(menu).toContain(`&amp;t=${t}`);
		for (const t of ["month", "year", "all"]) expect(html).toContain(`top ${t}</a>`);
	});

	test("keeps a manual continuation on empty filtered pages even with infinite scroll enabled", () => {
		const html = renderFeed({ sort: "hot", t: "week", view: "compact" }, "/r/test", {
			recentOnly: true,
			posts: { posts: [], after: "t3_next" },
		});
		expect(html).toContain("No posts from the past week on this page.");
		expect(html).toContain('href="/r/test?sort=hot&amp;t=week&amp;view=compact&amp;after=t3_next&amp;count=0"');
		expect(html).not.toContain('id="infinite-scroll-sentinel"');
	});

	test("carry the post count into the next page for ranks", () => {
		const html = renderFeed({ sort: "hot", view: "compact", count: "25" }, "/r/test");

		expect(html).toContain('<span class="rank d-only">26</span>');
		expect(html).toContain('data-count="25"');
	});

	test("keep request values out of the infinite scroll script", () => {
		const hostile = "hot';alert(1)//";
		const html = renderFeed({ sort: hostile, view: "compact" }, `/r/test?sort=${hostile}`);
		const scripts = html.split("<script>").slice(1).map((rest) => rest.split("</script>")[0]);

		expect(scripts).not.toBeEmpty();
		expect(scripts.join("\n")).not.toContain("alert(1)");
		expect(html).toContain('data-sort="hot\';alert(1)//"');
	});
});

describe("community details", () => {
	const about = {
		display_name: "test",
		subscribers: 1234567,
		accounts_active: 4321,
		created_utc: Math.floor(Date.now() / 1000) - 3 * 365 * 86400 - 3600,
		public_description: "A place to test",
	};

	test("say how big and old a community is, with who's there now", () => {
		const html = renderFeed({ sort: "hot" }, "/r/test", { about });

		expect(html).toContain('<span class="number">1,234,567</span> <span class="word">readers</span>');
		expect(html).toContain('<span class="number">4,321</span> <span class="word">users here now</span>');
		expect(html).toContain('<p class="titlebox-age">a community for 3 years</p>');
		expect(html).toContain("<dt>1.2M</dt><dd>Members</dd>");
		expect(html).toContain("<dt>4.3K</dt><dd>Online</dd>");
		expect(html).toMatch(/<p class="m-about-created">Created [A-Z][a-z]{2} \d{1,2}, \d{4}<\/p>/);
	});

	test("show its banner, or its color without a usable one", () => {
		const banner = (extra) => renderFeed({ sort: "hot" }, "/r/test", { about: { ...about, ...extra } });

		expect(banner({ banner_img: "https://b.thumbs.redditmedia.com/banner.png" })).toContain(
			"background-image:url(&quot;https://b.thumbs.redditmedia.com/banner.png&quot;)",
		);
		expect(banner({ banner_img: "javascript:alert(1)", key_color: "#0079d3" })).toContain("background-color:#0079d3");
	});
});

describe("sidebar search", () => {
	test("start limited to the community on its pages", () => {
		const html = renderFeed({ sort: "hot" }, "/r/test");
		expect(html).toContain("limit my search to r/test");
		expect(html).toContain('name="restrict_sr" value="on" checked');
		expect(html).toContain('<input type="hidden" name="sr" value="test">');
		expect(html).toContain('<select name="sort">');
	});

	test("search everything from home", () => {
		const html = renderFeed({ sort: "hot" }, "/", { isHomePage: true });
		expect(html).not.toContain('name="restrict_sr"');
		expect(html).toContain('name="include_over_18" value="on"');
	});
});
