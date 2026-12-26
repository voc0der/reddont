const fs = require("node:fs");
const path = require("node:path");
const dataDir = process.env.REDDONT_DATA_DIR;
if (!dataDir || !fs.existsSync(path.join(dataDir, ".reddit-auth-test")) || fs.existsSync(path.join(dataDir, "reddont.db"))) {
	throw new Error("Reddit auth tests require a marked, empty temporary directory");
}
const { db } = require("../db");
for (const username of ["owner", "reader", "second_owner"]) {
	db.query("INSERT INTO users (username, apiKey) VALUES (?, ?)").run(username, `reddont_${username}`);
}
db.query("INSERT INTO subscriptions (user_id, subreddit) VALUES (2, 'test')").run();
const post = {
	kind: "t3",
	data: {
		id: "post1", name: "t3_post1", author: "poster", title: "Authenticated feed",
		subreddit: "test", created: Date.now() / 1000 - 60, created_utc: Date.now() / 1000 - 60,
		num_comments: 1, score: 10, ups: 10, is_self: true, domain: "self.test",
		permalink: "/r/test/comments/post1/discussion/",
		url: "https://www.reddit.com/r/test/comments/post1/discussion/",
	},
};
// The account every saved credential signs in as writes the comment, so it
// offers edit and delete. Listings entity-escape the text's source too.
const comment = { kind: "t1", data: {
	id: "c1", name: "t1_c1", parent_id: "t3_post1", link_id: "t3_post1", subreddit: "test", author: "reader", body_html: "&lt;p&gt;Fixture comment&lt;/p&gt;",
	body: "Fixture comment &amp; source",
	permalink: "/r/test/comments/post1/discussion/c1/", ups: 3, score: 3, likes: false,
} };
// A text post of that account's.
const ownPost = { kind: "t3", data: {
	...post.data, id: "mine1", name: "t3_mine1", author: "reader", title: "My own post",
	selftext: "Original &lt;text&gt;", selftext_html: "&lt;div class=&quot;md&quot;&gt;&lt;p&gt;Original&lt;/p&gt;&lt;/div&gt;",
	permalink: "/r/test/comments/mine1/my_own_post/",
} };
// More of that account's posts, which Delete all and Edit all go through:
// a link post, which has no text to edit, and an archived text post, which
// Reddit won't edit.
const ownLink = { kind: "t3", data: {
	...post.data, id: "link1", name: "t3_link1", author: "reader", is_self: false, selftext: "",
	domain: "example.org", url: "https://example.org/", permalink: "/r/test/comments/link1/a_link/",
} };
const ownArchived = { kind: "t3", data: { ...ownPost.data, id: "old1", name: "t3_old1", archived: true } };
const ownThings = new Map([comment, ownPost, ownLink, ownArchived].map((thing) => [thing.data.name, thing]));
// Text saved by /api/editusertext, by fullname, which /api/info then lists.
const edited = new Map();
function editedThing(name) {
	const thing = ownThings.get(name) ?? null;
	const text = edited.get(name);
	if (!thing || text === undefined) return thing;
	const html = `<div class="md"><p>${escapeHtml(text)}</p>\n</div>`;
	return { ...thing, data: { ...thing.data, ...(thing.kind === "t1"
		? { body: escapeHtml(text), body_html: escapeHtml(html) }
		: { selftext: escapeHtml(text), selftext_html: text ? escapeHtml(html) : null }) } };
}
const escapeHtml = (text) => String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
// oauth.reddit.com sends back the whole new comment, its body as HTML since
// writes ask for raw_json, and its parent the thing it answers. Replies saying
// "bare" or "legacy" get only an ID, or the entity-escaped body listings carry.
function newReply(text, parent) {
	if (text === "bare") return { data: { id: "newreply" } };
	const html = `<div class="md"><p>${escapeHtml(text)}</p>\n</div>`;
	return { kind: "t1", data: {
		id: "newreply", name: "t1_newreply", parent_id: parent, link_id: "t3_post1", author: "owner",
		body: text, body_html: text === "legacy" ? escapeHtml(html) : html,
		permalink: "/r/test/comments/post1/discussion/newreply/", created: Date.now() / 1000, created_utc: Date.now() / 1000,
		ups: 1, score: 1, likes: true, edited: false, replies: "", score_hidden: false, archived: false, locked: false,
	} };
}
// Old reddit sends the new comment's fullname and its own markup instead (as
// seen 2026-12-02), then lists the comment in /api/info.api, its body
// entity-escaped. A reply saying "unlisted" isn't listed yet, and reading one
// saying "blocked" gets Reddit's block page.
let listedReply = null;
let throttledOnce = false;
let replyReadBlocked = false;
function oldRedditReply(text, parent) {
	const reply = newReply(text, parent);
	replyReadBlocked = text === "blocked";
	listedReply = ["unlisted", "blocked"].includes(text) ? null : { ...reply, data: { ...reply.data, body_html: escapeHtml(reply.data.body_html) } };
	const markup = `<div class="thing id-t1_newreply comment"><div class="md"><p>${escapeHtml(text)}</p></div></div>`;
	return { kind: "t1", data: {
		id: "t1_newreply", parent, link: "t3_post1", replies: "",
		content: markup, contentHTML: markup, contentText: text,
	} };
}
globalThis.fetch = async (input, options) => {
	const url = new URL(input);
	const headers = options?.headers || {};
	const body = options.body instanceof URLSearchParams ? Object.fromEntries(options.body) : undefined;
	fs.appendFileSync(path.join(dataDir, "requests.jsonl"), `${JSON.stringify({ host: url.hostname, path: url.pathname, headers, body, method: options.method, redirect: options.redirect })}\n`);
	// OAuth apps get a token named after them; apps ending in "-refused" don't.
	if (url.pathname === "/api/v1/access_token") {
		const app = atob(String(headers.Authorization).replace(/^Basic /, "")).replace(/:$/, "");
		return app.endsWith("-refused")
			? Response.json({ message: "Unauthorized", error: 401 }, { status: 401 })
			: Response.json({ access_token: `token-for-${app}`, token_type: "bearer", expires_in: 86400, scope: "*" });
	}
	if (url.pathname === "/api/me.json") {
		if (headers.Cookie === "reddit_session=expired") return Response.json({ data: { modhash: "" } });
		return Response.json({ data: { modhash: "fixture-modhash", name: "reader", link_karma: 30, comment_karma: 2688 } });
	}
	if (url.pathname === "/api/v1/me") {
		if (headers.Authorization === "Bearer expired") return new Response(null, { status: 401 });
		return Response.json({ name: "reader", link_karma: 30, comment_karma: 2688 });
	}
	if (["/api/submit", "/api/vote", "/api/comment", "/api/del", "/api/editusertext"].includes(url.pathname)) {
		if (headers.Authorization === "Bearer expired") return new Response(null, { status: 401 });
		// Rate limited on its first write only, or on every one.
		if (headers.Authorization === "Bearer throttled" && !throttledOnce) {
			throttledOnce = true;
			return new Response("Too Many Requests", { status: 429 });
		}
		if (headers.Authorization === "Bearer throttled-always") return new Response("Too Many Requests", { status: 429 });
		if (headers.Authorization === "Bearer redirect") return Response.redirect("https://www.reddit.com/login", 307);
		if (headers.Authorization === "Bearer limited") return Response.json({ json: { errors: [["RATELIMIT", "Try later", ""]] } });
		if (headers.Authorization === "Bearer unavailable") return new Response("Unavailable", { status: 503 });
		if (headers.Authorization === "Bearer suspended") return new Response("Forbidden", { status: 403 });
		if (headers.Authorization === "Bearer unexpected") return Response.json({ message: "unexpected" });
		if (url.pathname === "/api/vote" || url.pathname === "/api/del") return Response.json({});
		// oauth.reddit.com sends the edited thing back whole; old reddit its
		// fullname and markup, as for a new comment.
		if (url.pathname === "/api/editusertext") {
			edited.set(body.thing_id, body.text);
			const thing = editedThing(body.thing_id);
			const markup = `<div class="md"><p>${escapeHtml(body.text)}</p></div>`;
			const sent = headers.Cookie
				? { kind: thing.kind, data: { id: body.thing_id, content: markup, contentHTML: markup, contentText: body.text } }
				: { ...thing, data: { ...thing.data, ...(thing.kind === "t1"
					? { body: body.text, body_html: `<div class="md"><p>${escapeHtml(body.text)}</p>\n</div>` }
					: { selftext: body.text, selftext_html: body.text ? `<div class="md"><p>${escapeHtml(body.text)}</p>\n</div>` : null }) } };
			return Response.json({ json: { errors: [], data: { things: [sent] } } });
		}
		const reply = headers.Cookie ? oldRedditReply : newReply;
		const data = url.pathname === "/api/submit" ? { id: "newpost" } : { things: [reply(body.text, body.thing_id)] };
		return Response.json({ json: { errors: [], data } });
	}
	// Cookie feeds and searches read old reddit's page, then load its posts
	// from /api/info.api. oauth.reddit.com serves JSON without an extension.
	const listing = (children) =>
		/\.(json|api)$/.test(url.pathname) || url.hostname === "oauth.reddit.com"
			? Response.json({ data: { children, after: null } })
			: new Response(
					`<div id="siteTable">${children.map(({ data }) => `<div class="thing" data-fullname="${data.name}"></div>`).join("")}</div>`,
					{ headers: { "content-type": "text/html; charset=UTF-8" } },
				);
	const ids = String(url.searchParams.get("id")).split(",");
	if (/^\/api\/info(\.api)?$/.test(url.pathname) && ids.every((id) => ownThings.has(id))) {
		return listing(ids.map(editedThing));
	}
	// The account's posts, newest first, in two pages, and its comments. Old
	// reddit's page links the next one; JSON gives its cursor.
	const accountListing = url.pathname.match(/^\/user\/reader\/(submitted|comments)(\.json)?\/?$/);
	if (accountListing) {
		// More posts than a job tries when every write is refused.
		if (headers.Authorization === "Bearer suspended") {
			return listing([1, 2, 3, 4, 5, 6].map((n) => ({ kind: "t3", data: { ...ownPost.data, id: `many${n}`, name: `t3_many${n}` } })));
		}
		if (headers.Authorization === "Bearer newcomer") return listing([]);
		const second = url.searchParams.get("after") === "t3_link1";
		const [children, after] = accountListing[1] === "comments" ? [[comment], null]
			: second ? [[ownArchived], null] : [[ownPost, ownLink], "t3_link1"];
		const shown = children.map(({ data }) => editedThing(data.name));
		if (url.hostname === "oauth.reddit.com") return Response.json({ data: { children: shown, after } });
		const next = after ? `<a href="https://old.reddit.com${url.pathname}?count=2&amp;after=${after}" rel="nofollow next">next</a>` : "";
		return new Response(
			`<div id="siteTable">${shown.map(({ data }) => `<div class="thing" data-fullname="${data.name}"></div>`).join("")}</div>${next}`,
			{ headers: { "content-type": "text/html; charset=UTF-8" } },
		);
	}
	if (url.pathname === "/api/info.api" && url.searchParams.get("id") === "t1_newreply") {
		if (replyReadBlocked) return new Response("<body>Blocked</body>", { status: 403, headers: { "content-type": "text/html" } });
		return listing(listedReply ? [listedReply] : []);
	}
	if (url.pathname.startsWith("/r/broken/")) return new Response("Unavailable", { status: 503 });
	if (url.pathname.startsWith("/r/empty/")) return listing([]);
	// Communities Reddit blocks for cookies only, or for tokens only.
	if (url.pathname.startsWith("/r/cookieblocked/") && headers.Cookie) return new Response("Blocked", { status: 403 });
	if (url.pathname.startsWith("/r/oauthblocked/") && headers.Authorization) return new Response("Blocked", { status: 403 });
	if (!headers.Cookie && !headers.Authorization) return new Response("Blocked", { status: 403 });
	if (url.searchParams.has("after")) return new Response("Blocked", { status: 403 });
	if (/^\/subreddits\/search(\.json)?$/.test(url.pathname)) return listing([]);
	if (/\/about(\.json)?$/.test(url.pathname)) return Response.json({ data: { display_name: "test", subscribers: 42 } });
	// Discussions that take no new comments.
	for (const closed of ["locked", "archived"]) {
		if (url.pathname.startsWith(`/comments/${closed}1`)) {
			const shut = { ...post, data: { ...post.data, id: `${closed}1`, name: `t3_${closed}1`, [closed]: true } };
			return Response.json([{ data: { children: [shut] } }, { data: { children: [comment] } }]);
		}
	}
	if (url.pathname.startsWith("/comments/mine1")) {
		return Response.json([{ data: { children: [editedThing("t3_mine1")] } }, { data: { children: [comment] } }]);
	}
	if (url.pathname.startsWith("/comments/")) return Response.json([{ data: { children: [post] } }, { data: { children: [comment] } }]);
	return listing([post]);
};
// Delete all and Edit all wait between writes and after a rate limit; here
// they don't wait long.
Object.assign(require("../redditCleanup").timing, { intervalMs: 0, rateLimitedMs: 300 });
require("../index");
