const { afterAll, beforeAll, beforeEach, expect, test } = require("bun:test");
const { Database } = require("bun:sqlite");
const path = require("node:path");
const jwt = require("jsonwebtoken");
const { startServer } = require("../test-support/server.cjs");

const secret = "isolated-account-history-route-test-secret";
const session = `auth_token=${jwt.sign({ id: 2 }, secret)}`;
const realFetch = globalThis.fetch;
const cookie = { cookie: "reddit_session=mine" };
const token = { authorization: "Bearer mine" };
let server, db;

beforeAll(async () => {
	server = await startServer("reddit-auth-server.cjs", "reddit-auth-test", { JWT_SECRET_KEY: secret });
	db = new Database(path.join(server.dataDir, "reddont.db"));
});
beforeEach(() => {
	db.query("UPDATE users SET readOnly = 1, redditAuthHeaders = NULL WHERE id = 2").run();
});
afterAll(async () => { db?.close(); await server?.stop(); });

function writeAs(credential) {
	db.query("UPDATE users SET readOnly = 0, redditAuthHeaders = ? WHERE id = 2").run(JSON.stringify(credential));
}
function get(route) {
	return realFetch(server.baseUrl + route, { headers: { Cookie: session }, redirect: "manual" });
}

test.each([["a cookie", cookie], ["a token", token]])("writing with %s, the header shows the account's karma, linking its posts and comments", async (_, credential) => {
	writeAs(credential);
	const html = await (await get("/r/test")).text();
	expect(html).toContain(
		'<a class="account-link" href="/dashboard?view=compact">reader</a><span class="userkarma d-only">(' +
			`<a href="/user/reader/submitted?view=compact" title="u/reader's post karma">30</a>·` +
			`<a href="/user/reader/comments?view=compact" title="u/reader's comment karma">2,688</a>)</span>`,
	);
	expect(html).toContain('<a class="m-menu-item" href="/user/reader/submitted?view=compact">');
	expect(html).toContain('<span class="m-menu-count" title="comment karma">2,688</span>');
});

test("read-only, the header shows no karma, the pages aren't found, and Reddit isn't asked who's writing", async () => {
	db.query("UPDATE users SET redditAuthHeaders = ? WHERE id = 2").run(JSON.stringify(token));
	const count = server.requests().length;
	expect(await (await get("/r/test")).text()).not.toContain("userkarma");
	expect((await get("/user/reader/comments")).status).toBe(404);
	expect(server.requests().slice(count).map((call) => call.path)).not.toContain("/api/v1/me");
});

test.each([["a cookie", cookie], ["a token", token]])("with %s, the account's posts list newest first, in pages", async (_, credential) => {
	writeAs(credential);
	const first = await get("/user/reader/submitted");
	expect(first.status).toBe(200);
	const html = await first.text();
	expect(html).toContain("<title>posts by reader · reddont </title>");
	expect(html).toContain('<li class="selected"><a href="/user/reader/submitted?view=compact">submitted</a></li>');
	expect(html).toContain('<a href="/user/reader/comments?view=compact">comments</a>');
	expect(html.indexOf("/comments/mine1?")).toBeGreaterThan(-1);
	expect(html.indexOf("/comments/mine1?")).toBeLessThan(html.indexOf("/comments/link1?"));
	expect(html).toContain('href="/user/reader/submitted?view=compact&amp;after=t3_link1&amp;count=2"');

	const next = await (await get("/user/reader/submitted?view=compact&after=t3_link1&count=2")).text();
	expect(next).toContain("/comments/old1?");
	expect(next).not.toContain("/comments/mine1?");
	expect(next).not.toContain("view more:");
});

test("the account's comments list under the post each is on, with edit and delete offered", async () => {
	writeAs(token);
	const html = await (await get("/user/Reader/comments?view=card")).text();
	expect(html).toContain("<title>comments by reader · reddont </title>");
	expect(html).toContain('<a class="saved-comment-title" href="/comments/post1?view=card">Authenticated feed</a>');
	expect(html).toContain('<a href="/r/test?view=card">r/test</a>');
	expect(html).toContain("Fixture comment");
	expect(html).toContain('href="/reddit/edit/post1/c1"');
	expect(html).toContain('href="/reddit/delete/post1/c1"');
	expect(html).toContain('<li class="selected"><a href="/user/reader/comments?view=card">comments</a></li>');
});

test("an account without posts or comments, or without more of them, says so", async () => {
	writeAs({ authorization: "Bearer newcomer" });
	for (const [route, message] of [
		["/user/reader/submitted", "No posts yet."],
		["/user/reader/comments", "No comments yet."],
		["/user/reader/submitted?after=t3_link1&count=25", "Nothing more."],
	]) {
		expect(await (await get(route)).text()).toContain(`<p class="search-message">${message}</p>`);
	}
});

test("another account's pages and other listings aren't found", async () => {
	writeAs(token);
	for (const route of ["/user/someone/comments", "/user/reader/gilded", "/user/reader/constructor"]) {
		expect((await get(route)).status).toBe(404);
	}
});

test("when Reddit doesn't say who's writing, the header leaves the karma out and the pages say so", async () => {
	writeAs({ authorization: "Bearer expired" });
	expect(await (await get("/r/test")).text()).not.toContain("userkarma");
	const page = await get("/user/reader/comments");
	expect(page.status).toBe(502);
	expect(await page.text()).toContain("Reddit couldn't load your comments.");
});
