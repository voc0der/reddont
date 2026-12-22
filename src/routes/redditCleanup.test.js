const { afterAll, beforeAll, beforeEach, expect, test } = require("bun:test");
const { Database } = require("bun:sqlite");
const path = require("node:path");
const jwt = require("jsonwebtoken");
const { startServer, withLockedDatabase } = require("../test-support/server.cjs");

const secret = "isolated-reddit-cleanup-test-secret";
const csrf = "isolated-reddit-cleanup-test-csrf-cookie";
const realFetch = globalThis.fetch;
const session = `auth_token=${jwt.sign({ id: 2 }, secret)}; csrf_token=${csrf}`;
let server, db;

beforeAll(async () => {
	server = await startServer("reddit-auth-server.cjs", "reddit-auth-test", { JWT_SECRET_KEY: secret });
	db = new Database(path.join(server.dataDir, "reddont.db"));
});
beforeEach(() => {
	db.query("UPDATE users SET readOnly = 1, redditAuthHeaders = NULL WHERE id = 2").run();
});
afterAll(async () => { db?.close(); await server?.stop(); });

function request(route, fields) {
	const body = fields && new URLSearchParams(fields);
	if (body && !body.has("_csrf")) body.set("_csrf", csrf);
	return realFetch(server.baseUrl + route, { headers: { Cookie: session }, method: body ? "POST" : "GET", body, redirect: "manual" });
}
function writeAs(headers) {
	db.query("UPDATE users SET readOnly = 0, redditAuthHeaders = ? WHERE id = 2").run(JSON.stringify(headers));
}
// The job runs in the background; the dashboard reads its status here.
async function finished() {
	for (let i = 0; i < 100; i++) {
		const status = await (await request("/reddit/cleanup/status")).json();
		if (status?.state !== "running") return status;
		await new Promise((resolve) => setTimeout(resolve, 50));
	}
	throw new Error("The job never finished");
}
function writes(since) {
	return server.requests().slice(since).filter((call) => call.method === "POST");
}

test("the dashboard puts Delete all and Edit all under Save Preferences, before the API key, ready only while writing", async () => {
	const readOnly = await (await request("/dashboard")).text();
	const save = readOnly.indexOf("Save Preferences</button>");
	const zone = readOnly.indexOf('<fieldset class="dashboard-fieldset danger-zone" id="reddit-cleanup">');
	expect(save).toBeGreaterThan(0);
	expect(zone).toBeGreaterThan(save);
	expect(readOnly.indexOf("<h2>api key</h2>")).toBeGreaterThan(zone);
	expect(readOnly).toContain("<legend>delete or edit all reddit posts - burner account only</legend>");
	expect(readOnly).toContain('<button class="danger-btn" type="submit" name="action" value="delete" disabled>Delete all reddit posts</button>');
	expect(readOnly).toContain('<button class="danger-btn" type="submit" name="action" value="edit" disabled>Edit all reddit posts</button>');
	expect(readOnly).toContain("Uncheck Read-only and save your own session cookie or bearer token to use these.");
	// Read-only can't start one either.
	const count = server.requests().length;
	expect((await request("/reddit/cleanup", { action: "delete", confirmed: "1" })).status).toBe(403);
	expect(server.requests()).toHaveLength(count);

	writeAs({ authorization: "Bearer mine" });
	const writing = await (await request("/dashboard")).text();
	expect(writing).toContain('<button class="danger-btn" type="submit" name="action" value="delete">Delete all reddit posts</button>');
	expect(writing).toContain('<button class="danger-btn" type="submit" name="action" value="edit">Edit all reddit posts</button>');
	// The prompt names the account the credential signs in to.
	expect(writing).toContain('<form id="cleanup-form" action="/reddit/cleanup" method="POST" data-account="reader">');
	expect(writing).toContain('<input type="hidden" name="confirmed" value="">');
	expect(writing).toContain("window.confirm(question)");
	expect(writing).not.toContain("Uncheck Read-only");
});

test("without the prompt's confirmation, a page asks first and nothing reaches Reddit", async () => {
	writeAs({ authorization: "Bearer mine" });
	const count = writes(0).length;
	const deleting = await request("/reddit/cleanup", { action: "delete", includeComments: "1" });
	expect(deleting.status).toBe(200);
	const page = await deleting.text();
	expect(page).toContain("<h1>Delete all reddit posts</h1>");
	expect(page).toContain("Delete every post and comment of u/reader on Reddit? This cannot be undone.");
	expect(page).toContain('<input type="hidden" name="confirmed" value="1">');
	expect(page).toContain('<input type="hidden" name="includeComments" value="1">');
	expect(page).toContain('<button class="danger-btn" type="submit">Delete all reddit posts</button>');

	const editing = await (await request("/reddit/cleanup", { action: "edit", text: "Line one\n<gone>" })).text();
	expect(editing).toContain("Replace the text of every text post of u/reader with the text below?");
	expect(editing).toContain('<pre class="cleanup-text">Line one\n&lt;gone&gt;</pre>');
	expect(editing).not.toContain('name="includeComments"');

	// Edit all needs its text; neither starts without a known action.
	for (const text of ["", "   ", "x".repeat(10001)]) {
		const response = await request("/reddit/cleanup", { action: "edit", text, confirmed: "1" });
		expect(response.status).toBe(303);
		expect(response.headers.get("location")).toBe("/dashboard?message=cleanup-text-invalid#reddit-cleanup");
	}
	expect((await request("/reddit/cleanup", { action: "wipe", confirmed: "1" })).status).toBe(400);
	expect(writes(0)).toHaveLength(count);
});

test("Delete all deletes every post, older pages included, and comments only when asked", async () => {
	for (const headers of [{ authorization: "Bearer mine" }, { cookie: "reddit_session=mine" }]) {
		writeAs(headers);
		let since = server.requests().length;
		const started = await request("/reddit/cleanup", { action: "delete", confirmed: "1" });
		expect(started.status).toBe(303);
		expect(started.headers.get("location")).toBe("/dashboard?message=cleanup-started#reddit-cleanup");
		const status = await finished();
		expect(status).toMatchObject({ action: "delete", state: "done", account: "reader", found: 3, done: 3, skipped: 0, failed: 0 });
		expect(status.summary).toBe("Finished with the posts of u/reader: 3 deleted, 0 skipped, 0 failed.");
		const host = headers.cookie ? "old.reddit.com" : "oauth.reddit.com";
		expect(writes(since).map((call) => [call.host, call.path, call.body.id])).toEqual(
			["t3_mine1", "t3_link1", "t3_old1"].map((id) => [host, "/api/del", id]),
		);
		// Both pages of posts were read, and a second pass found nothing new.
		const listings = server.requests().slice(since).filter((call) => call.path.startsWith("/user/reader/"));
		expect(listings.map((call) => call.path)).toEqual(Array(4).fill(headers.cookie ? "/user/reader/submitted/" : "/user/reader/submitted"));
		expect(listings.every((call) => call.redirect === "manual" && call.headers.Cookie === headers.cookie)).toBe(true);

		since = server.requests().length;
		await request("/reddit/cleanup", { action: "delete", includeComments: "1", confirmed: "1" });
		expect(await finished()).toMatchObject({ state: "done", found: 4, done: 4 });
		expect(writes(since).map((call) => call.body.id)).toEqual(["t3_mine1", "t3_link1", "t3_old1", "t1_c1"]);
	}
	const dashboard = await (await request("/dashboard")).text();
	expect(dashboard).toContain('<p class="dashboard-help" id="cleanup-status" role="status">Finished with the posts and comments of u/reader: 4 deleted, 0 skipped, 0 failed.</p>');
});

test("Edit all replaces each text post's and comment's text, leaving link posts, archived posts, and ones already done", async () => {
	writeAs({ authorization: "Bearer mine" });
	let since = server.requests().length;
	await request("/reddit/cleanup", { action: "edit", text: "Overwritten & gone", includeComments: "1", confirmed: "1" });
	const status = await finished();
	expect(status).toMatchObject({ action: "edit", state: "done", found: 4, done: 2, skipped: 2, failed: 0 });
	const edits = writes(since);
	expect(edits.map((call) => [call.path, call.body.thing_id])).toEqual([["/api/editusertext", "t3_mine1"], ["/api/editusertext", "t1_c1"]]);
	expect(edits.every((call) => call.body.text === "Overwritten & gone")).toBe(true);
	// The status never carries the replacement text.
	expect(JSON.stringify(status)).not.toContain("Overwritten");

	// Run again, everything already says it.
	since = server.requests().length;
	await request("/reddit/cleanup", { action: "edit", text: "Overwritten & gone", includeComments: "1", confirmed: "1" });
	expect(await finished()).toMatchObject({ state: "done", done: 0, skipped: 4 });
	expect(writes(since)).toEqual([]);
});

test("a rate limit is waited out, Stop ends a job before its next write, and Read-only stops one too", async () => {
	writeAs({ authorization: "Bearer throttled" });
	let since = server.requests().length;
	await request("/reddit/cleanup", { action: "delete", confirmed: "1" });
	expect(await finished()).toMatchObject({ state: "done", done: 3, failed: 0 });
	// The first delete was refused once and sent again.
	expect(writes(since).map((call) => call.body.id)).toEqual(["t3_mine1", "t3_mine1", "t3_link1", "t3_old1"]);

	writeAs({ authorization: "Bearer throttled-always" });
	since = server.requests().length;
	await request("/reddit/cleanup", { action: "delete", confirmed: "1" });
	// One job at a time.
	const again = await request("/reddit/cleanup", { action: "delete", confirmed: "1" });
	expect(again.headers.get("location")).toBe("/dashboard?message=cleanup-running#reddit-cleanup");
	const running = await (await request("/dashboard")).text();
	expect(running).toContain('id="cleanup-status" role="status" data-running="1"');
	expect(running).toContain('<form id="cleanup-stop" action="/reddit/cleanup/stop" method="POST">');
	expect(running).toContain('value="delete" disabled>Delete all reddit posts');
	const stop = await request("/reddit/cleanup/stop", {});
	expect(stop.headers.get("location")).toBe("/dashboard?message=cleanup-stopping#reddit-cleanup");
	const stopped = await finished();
	expect(stopped).toMatchObject({ state: "stopped", done: 0 });
	expect(stopped.summary).toStartWith("Stopped. Deleting the posts of u/reader");
	expect(writes(since).length).toBeLessThanOrEqual(2);

	// Checking Read-only while a job waits stops it at its next thing. The
	// server saves it, as for the reader: SQLite would refuse the job's read
	// while another process writes.
	writeAs({ authorization: "Bearer throttled-always" });
	await request("/reddit/cleanup", { action: "delete", confirmed: "1" });
	expect((await request("/update-preferences", { readOnly: "1" })).status).toBe(302);
	const halted = await (async () => {
		for (let i = 0; i < 100; i++) {
			const dashboard = await (await request("/dashboard")).text();
			if (!dashboard.includes("data-running")) return dashboard;
			await new Promise((resolve) => setTimeout(resolve, 50));
		}
		throw new Error("The job never stopped");
	})();
	expect(halted.match(/id="cleanup-status"[^>]*>[^<]*/)?.[0]).toContain("Stopped: Read-only was checked, or your Reddit credential changed.");
});

test("refused writes are counted with the last reason, and without an account to list nothing is tried", async () => {
	writeAs({ authorization: "Bearer unavailable" });
	const since = server.requests().length;
	await request("/reddit/cleanup", { action: "delete", confirmed: "1" });
	const status = await finished();
	expect(status).toMatchObject({ state: "done", done: 0, failed: 3 });
	expect(status.summary).toContain("Last failure: Reddit did not confirm the action. Check Reddit before trying again.");
	expect(writes(since)).toHaveLength(3);

	// Without an account to list, nothing is tried.
	writeAs({ authorization: "Bearer expired" });
	await request("/reddit/cleanup", { action: "delete", confirmed: "1" });
	expect((await finished()).summary).toStartWith("Reddit did not say which account your credential signs in to.");
});

test("five refusals in a row end a job, rather than one for every post", async () => {
	writeAs({ authorization: "Bearer suspended" });
	const since = server.requests().length;
	await request("/reddit/cleanup", { action: "delete", confirmed: "1" });
	const status = await finished();
	expect(status).toMatchObject({ state: "failed", found: 5, done: 0, failed: 5 });
	expect(status.summary).toStartWith("Stopped after 5 failures in a row.");
	expect(writes(since).map((call) => call.body.id)).toEqual([1, 2, 3, 4, 5].map((n) => `t3_many${n}`));
});

test("a job that breaks says so, and another can start", async () => {
	writeAs({ authorization: "Bearer throttled-always" });
	await request("/reddit/cleanup", { action: "delete", confirmed: "1" });
	// It can't check Read-only before its next write, so it doesn't write.
	await withLockedDatabase(server.dataDir, () => server.waitForLog("database is locked"));
	const status = await finished();
	expect(status.state).toBe("failed");
	expect(status.summary).toStartWith("Something went wrong. Check Reddit, then run it again.");

	writeAs({ authorization: "Bearer mine" });
	await request("/reddit/cleanup", { action: "delete", confirmed: "1" });
	expect(await finished()).toMatchObject({ state: "done", done: 3 });
});
