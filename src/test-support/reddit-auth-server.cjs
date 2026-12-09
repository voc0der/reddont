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
const comment = { kind: "t1", data: {
	id: "c1", parent_id: "t3_post1", author: "reader", body_html: "&lt;p&gt;Fixture comment&lt;/p&gt;",
	permalink: "/r/test/comments/post1/discussion/c1/", ups: 3, score: 3, likes: false,
} };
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
		return Response.json({ data: { modhash: headers.Cookie === "reddit_session=expired" ? "" : "fixture-modhash" } });
	}
	if (["/api/submit", "/api/vote", "/api/comment"].includes(url.pathname)) {
		if (headers.Authorization === "Bearer expired") return new Response(null, { status: 401 });
		if (headers.Authorization === "Bearer redirect") return Response.redirect("https://www.reddit.com/login", 307);
		if (headers.Authorization === "Bearer limited") return Response.json({ json: { errors: [["RATELIMIT", "Try later", ""]] } });
		if (headers.Authorization === "Bearer unavailable") return new Response("Unavailable", { status: 503 });
		if (headers.Authorization === "Bearer unexpected") return Response.json({ message: "unexpected" });
		if (url.pathname === "/api/vote") return Response.json({});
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
	if (url.pathname.startsWith("/comments/")) return Response.json([{ data: { children: [post] } }, { data: { children: [comment] } }]);
	return listing([post]);
};
require("../index");
