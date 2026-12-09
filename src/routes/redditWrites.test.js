const { afterAll, beforeAll, beforeEach, expect, test } = require("bun:test");
const { Database } = require("bun:sqlite");
const path = require("node:path");
const jwt = require("jsonwebtoken");
const { startServer } = require("../test-support/server.cjs");

const secret = "isolated-write-action-test-secret";
const csrf = "isolated-write-action-test-csrf-cookie";
const realFetch = globalThis.fetch;
const session = `auth_token=${jwt.sign({ id: 2 }, secret)}; csrf_token=${csrf}`;
const vote = ["/reddit/vote", { id: "t3_post1", dir: "1" }];
const submit = ["/reddit/submit", { kind: "self", sr: "test", title: "A post", text: "First line\nSecond line" }];
const reply = ["/reddit/reply/post1/c1", { text: "A reply" }];
const postComment = ["/reddit/reply/post1", { text: "A comment" }];
const actions = [vote, submit, reply, postComment];
let server, db;

function start(env) {
	return startServer("reddit-auth-server.cjs", "reddit-auth-test", {
		JWT_SECRET_KEY: secret, USE_REDDIT_OAUTH: "true", REDDIT_APP_ID: "instance-app-1", ...env,
	});
}
beforeAll(async () => {
	server = await start();
	db = new Database(path.join(server.dataDir, "reddont.db"));
	db.query("UPDATE users SET redditAuthHeaders = ?, shareRedditCookie = 1 WHERE id = 1")
		.run(JSON.stringify({ cookie: "reddit_session=donor" }));
});
beforeEach(() => {
	db.query("UPDATE users SET readOnly = 1, redditAuthHeaders = NULL, redditOAuthAppId = NULL WHERE id = 2").run();
});
afterAll(async () => { db?.close(); await server?.stop(); });

function request(route, fields, target = server, cookie = session) {
	const body = fields && new URLSearchParams(fields);
	if (body && !body.has("_csrf")) body.set("_csrf", csrf);
	return realFetch(target.baseUrl + route, { headers: { Cookie: cookie }, method: body ? "POST" : "GET", body, redirect: "manual" });
}
function credential(value) {
	db.query("UPDATE users SET redditAuthHeaders = ? WHERE id = 2").run(JSON.stringify(value));
}
function writeRequests() {
	return server.requests().filter(({ path }) => path !== "/api/v1/access_token");
}
// What the form under a comment sends, or, given its route, the form at the
// top of a post's comments.
function inlineReply(fields, route = reply[0]) {
	return realFetch(server.baseUrl + route, {
		method: "POST", redirect: "manual", body: new URLSearchParams(fields),
		headers: { Cookie: session, Accept: "application/json", "X-CSRF-Token": csrf },
	});
}

test("Read-only starts checked and old preference forms preserve it. Rechecking disables all actions immediately", async () => {
	expect(db.query("INSERT INTO users (username) VALUES ('new-writer') RETURNING readOnly").get().readOnly).toBe(1);
	credential({ authorization: "Bearer mine" });
	expect(await (await request("/dashboard")).text()).toMatch(/id="pref-read-only"[^>]*checked/);
	await request("/update-preferences", { themePreference: "light" });
	const readOnly = await (await request("/comments/post1")).text();
	expect(readOnly).not.toContain("data-vote-id=");
	expect(readOnly).not.toContain('href="/reddit/');
	expect(readOnly).not.toContain('action="/reddit/');
	expect(readOnly).not.toContain("data-inline-reply");
	expect(readOnly).not.toContain("/replies.js");
	const count = writeRequests().length;
	for (const action of actions) expect((await request(...action)).status).toBe(403);
	expect(writeRequests()).toHaveLength(count);

	await request("/update-preferences", { readOnly: "0" });
	const page = await (await request("/comments/post1")).text();
	expect(page).toContain('href="/reddit/submit?sr=test"');
	expect(page).toContain('href="/reddit/reply/post1/c1" data-inline-reply');
	expect(page).toContain('<form class="inline-reply post-comment" action="/reddit/reply/post1" method="post">');
	expect(page).toContain(`<input type="hidden" name="_csrf" value="${csrf}"><textarea name="text"`);
	expect(page).toContain('src="/replies.js"');
	for (const id of ["t3_post1", "t1_c1"]) expect(page).toContain(`data-vote-id="${id}"`);
	await request("/update-preferences", [["readOnly", "0"], ["readOnly", "1"]]);
	for (const action of actions) expect((await request(...action)).status).toBe(403);
});

test("shared credentials, app-only access, missing sessions, and invalid CSRF cannot write", async () => {
	await request("/update-preferences", { readOnly: "0" });
	const count = writeRequests().length;
	for (const action of actions) expect((await request(...action)).status).toBe(403);
	db.query("UPDATE users SET redditOAuthAppId = 'personal-app' WHERE id = 2").run();
	credential({ cookie: "tracking=123" });
	for (const action of actions) expect((await request(...action)).status).toBe(403);
	for (const [route, fields] of actions) expect((await request(route, fields, server, `csrf_token=${csrf}`)).status).toBe(302);
	credential({ authorization: "Bearer mine" });
	for (const [route, fields] of actions) expect((await request(route, { ...fields, _csrf: "mismatch" })).status).toBe(403);
	expect(writeRequests()).toHaveLength(count);
});

test("text posts, links, comment replies and votes use only the owner's credential even with an app set first", async () => {
	await request("/update-preferences", { readOnly: "0", redditAuthPrimary: "oauth" });
	db.query("UPDATE users SET redditOAuthAppId = 'personal-app' WHERE id = 2").run();
	const link = { kind: "link", sr: "r/test", title: "Link", url: "https://example.org/" };
	for (const headers of [{ authorization: "Bearer mine" }, { cookie: "reddit_session=mine", authorization: "Bearer other" }]) {
		credential(headers);
		const count = server.requests().length;
		for (const [route, fields, location] of [
			[...submit, "/comments/newpost"], [submit[0], link, "/comments/newpost"],
			[...reply, "/comments/post1/comment/newreply"], [...postComment, "/comments/post1/comment/newreply"],
		]) {
			const result = await request(route, fields);
			expect(result.status).toBe(303);
			expect(result.headers.get("location")).toBe(location);
		}
		for (const dir of ["1", "-1", "0"]) expect((await request(vote[0], { id: "t1_c1", dir })).status).toBe(204);
		const calls = server.requests().slice(count);
		const writes = calls.filter((call) => call.method === "POST");
		expect(writes.map((call) => call.path)).toEqual(["/api/submit", "/api/submit", "/api/comment", "/api/comment", "/api/vote", "/api/vote", "/api/vote"]);
		expect(writes[0].body).toEqual({ ...submit[1], api_type: "json", raw_json: "1" });
		expect(writes[1].body).toEqual({ ...link, sr: "test", api_type: "json", raw_json: "1" });
		expect(writes[2].body).toMatchObject({ thing_id: "t1_c1", text: reply[1].text });
		// A comment on the post itself answers the post.
		expect(writes[3].body).toMatchObject({ thing_id: "t3_post1", text: postComment[1].text });
		expect(writes.slice(4).map(({ body }) => [body.id, body.dir])).toEqual(["1", "-1", "0"].map(dir => ["t1_c1", dir]));
		expect(calls).toHaveLength(headers.cookie ? 14 : 7);
		for (const call of calls) {
			expect(call.redirect).toBe("manual");
			expect(call.host).toBe(headers.cookie ? "old.reddit.com" : "oauth.reddit.com");
			expect(call.headers.Cookie).toBe(headers.cookie);
			expect(call.headers.Authorization).toBe(headers.cookie ? undefined : "Bearer mine");
			if (headers.cookie && call.method === "POST") expect(call.headers["X-Modhash"]).toBe("fixture-modhash");
		}
	}
});

test("invalid input never reaches Reddit, failed submissions retain drafts and are never retried", async () => {
	await request("/update-preferences", { readOnly: "0" });
	credential({ authorization: "Bearer mine" });
	let count = server.requests().length;
	for (const [route, fields] of [
		[vote[0], { id: "t2_user", dir: "1" }], [vote[0], { id: "t1_valid", dir: "2" }],
		[submit[0], { ...submit[1], sr: "one+two" }], [submit[0], { ...submit[1], title: "  " }],
		[submit[0], { ...submit[1], kind: "link", url: "ftp://example.org" }], [submit[0], { ...submit[1], kind: "video" }],
		[reply[0], { text: "   " }], ["/reddit/reply/post1/t3_wrong", reply[1]],
		[postComment[0], { text: "   " }], [postComment[0], { text: "x".repeat(10001) }], ["/reddit/reply/t3_post1", postComment[1]],
	]) expect((await request(route, fields)).status).toBe(400);
	expect(server.requests()).toHaveLength(count);

	for (const [token, status] of [["expired", 403], ["redirect", 502], ["limited", 422], ["unavailable", 502], ["unexpected", 502]]) {
		credential({ authorization: `Bearer ${token}` });
		for (const [route, fields] of actions) {
			const response = await request(route, fields);
			expect(response.status).toBe(status);
			if (fields.text) expect(await response.text()).toContain(fields.text);
			expect(server.requests()).toHaveLength(++count);
		}
	}
	credential({ cookie: "reddit_session=expired" });
	expect((await request(...submit)).status).toBe(403);
	expect(server.requests().slice(count).map(call => call.path)).toEqual(["/api/me.json"]);
});

test("a reply posted from the form under its comment comes back ready to nest there, and failures stay with the form", async () => {
	await request("/update-preferences", { readOnly: "0" });
	credential({ authorization: "Bearer mine" });
	let count = writeRequests().length;

	const posted = await inlineReply({ text: "<script>alert(1)</script> & more", depth: "1" });
	expect(posted.status).toBe(200);
	const { html } = await posted.json();
	expect(html).toMatch(/<div class="comment\s+alt"><details id="newreply" open/);
	expect(html).toContain("<p>&lt;script&gt;alert(1)&lt;/script&gt; &amp; more</p>");
	expect(html).not.toContain("<script");
	// Reddit counts its author's upvote, and the reply can be answered in turn.
	expect(html).toMatch(/<button[^>]*data-vote-id="t1_newreply" value="1"[^>]*aria-pressed="true"/);
	expect(html).toContain('href="/reddit/reply/post1/newreply" data-inline-reply');
	expect(html).toContain('<a href="#c1">parent</a>');
	expect(writeRequests().slice(count).map(call => [call.path, call.body.thing_id])).toEqual([["/api/comment", "t1_c1"]]);

	expect((await (await inlineReply({ text: "Deeper", depth: "2" })).json()).html).toMatch(/<div class="comment\s+"><details id="newreply"/);
	expect((await (await inlineReply({ text: "legacy", depth: "x" })).json()).html).toMatch(/<div class="comment\s+alt">[\s\S]*<p>legacy<\/p>/);
	// Without the comment itself, the reader goes to its thread instead.
	expect(await (await inlineReply({ text: "bare" })).json()).toEqual({ location: "/comments/post1/comment/newreply" });

	count = writeRequests().length;
	const empty = await inlineReply({ text: "   " });
	expect(empty.status).toBe(400);
	expect(await empty.json()).toEqual({ error: "Enter a reply of up to 10,000 characters." });
	expect(writeRequests()).toHaveLength(count);
	credential({ authorization: "Bearer limited" });
	const limited = await inlineReply({ text: "Too soon" });
	expect(limited.status).toBe(422);
	expect(await limited.json()).toEqual({ error: "Reddit declined the action (RATELIMIT)." });
	expect(writeRequests()).toHaveLength(count + 1);
});

test("a reply posted with a session cookie is read back from old reddit to nest under its comment", async () => {
	await request("/update-preferences", { readOnly: "0" });
	credential({ cookie: "reddit_session=mine" });
	const count = writeRequests().length;

	const posted = await inlineReply({ text: "<b>bold</b> & more", depth: "1" });
	expect(posted.status).toBe(200);
	const { html } = await posted.json();
	expect(html).toMatch(/<div class="comment\s+alt"><details id="newreply" open/);
	expect(html).toContain("<p>&lt;b&gt;bold&lt;/b&gt; &amp; more</p>");
	expect(html).toMatch(/<button[^>]*data-vote-id="t1_newreply" value="1"[^>]*aria-pressed="true"/);
	const calls = writeRequests().slice(count);
	expect(calls.map((call) => [call.method || "GET", call.host, call.path])).toEqual([
		["GET", "old.reddit.com", "/api/me.json"],
		["POST", "old.reddit.com", "/api/comment"],
		["GET", "old.reddit.com", "/api/info.api"],
	]);
	expect(calls[2].redirect).toBe("manual");
	expect(calls[2].headers.Cookie).toBe("reddit_session=mine");

	// The reply is posted either way. Until old reddit lists it, or while it
	// refuses the read, the reader goes to its thread.
	for (const text of ["unlisted", "blocked"]) {
		const response = await inlineReply({ text });
		expect(response.status).toBe(200);
		expect(await response.json()).toEqual({ location: "/comments/post1/comment/newreply" });
	}
});

test("a comment on the post itself, from the form above the comments, comes back ready to lead them", async () => {
	await request("/update-preferences", { readOnly: "0" });
	for (const headers of [{ authorization: "Bearer mine" }, { cookie: "reddit_session=mine" }]) {
		credential(headers);
		const count = writeRequests().length;
		// The depth a client sends doesn't matter: a comment on the post is top level.
		const posted = await inlineReply({ text: "<i>First</i> & foremost", depth: "3" }, postComment[0]);
		expect(posted.status).toBe(200);
		const { html } = await posted.json();
		expect(html).toMatch(/<div class="comment first\s*"><details id="newreply" open/);
		expect(html).toContain("<p>&lt;i&gt;First&lt;/i&gt; &amp; foremost</p>");
		expect(html).toMatch(/<button[^>]*data-vote-id="t1_newreply" value="1"[^>]*aria-pressed="true"/);
		expect(html).toContain('href="/reddit/reply/post1/newreply" data-inline-reply');
		// It answers the post, so it has no parent comment to link to.
		expect(html).not.toContain(">parent</a>");
		const comments = writeRequests().slice(count).filter((call) => call.path === "/api/comment");
		expect(comments.map((call) => call.body.thing_id)).toEqual(["t3_post1"]);
	}

	credential({ authorization: "Bearer mine" });
	const empty = await inlineReply({ text: " " }, postComment[0]);
	expect(empty.status).toBe(400);
	expect(await empty.json()).toEqual({ error: "Enter a comment of up to 10,000 characters." });

	// Without scripts the same form shows its own page on a refusal, keeping the text.
	credential({ authorization: "Bearer limited" });
	const refused = await request(...postComment);
	expect(refused.status).toBe(422);
	const page = await refused.text();
	expect(page).toContain("<h1>Comment on post</h1>");
	expect(page).toContain('<a href="/comments/post1">View post</a>');
	expect(page).toContain('action="/reddit/reply/post1"');
	expect(page).toContain(">A comment</textarea>");
	expect(page).not.toContain('name="title"');

	// Locked and archived discussions take no new comments, so they show no form.
	credential({ authorization: "Bearer mine" });
	for (const closed of ["locked1", "archived1"]) {
		const discussion = await (await request(`/comments/${closed}`)).text();
		expect(discussion).toContain('src="/replies.js"');
		expect(discussion).not.toContain("post-comment");
		expect(discussion).not.toContain(`action="/reddit/reply/${closed}"`);
	}
});

test("an operator can enforce Read-only even for previously opted-in accounts", async () => {
	const locked = await start({ REDDONT_READ_ONLY: "true" });
	const lockedDb = new Database(path.join(locked.dataDir, "reddont.db"));
	try {
		lockedDb.query("UPDATE users SET readOnly = 0, redditAuthHeaders = ? WHERE id = 2").run(JSON.stringify({ authorization: "Bearer mine" }));
		const html = await (await request("/dashboard", undefined, locked)).text();
		expect(html).toMatch(/id="pref-read-only"[^>]*checked[^>]*disabled/);
		await request("/update-preferences", { readOnly: "0" }, locked);
		for (const [route, fields] of actions) expect((await request(route, fields, locked)).status).toBe(403);
		expect(locked.requests().filter(call => call.path !== "/api/v1/access_token")).toEqual([]);
	} finally {
		lockedDb.close();
		await locked.stop();
	}
});
