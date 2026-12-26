const { afterAll, beforeAll, describe, expect, test } = require("bun:test");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const jwt = require("jsonwebtoken");
const { startServer, withLockedDatabase } = require("../test-support/server.cjs");

// What reddont does with a request before and after a page's own code: its
// files, its limits, and what a browser may keep.
const secret = "isolated-requests-test-session-secret";
const csrf = "isolated-csrf-token-for-request-tests";
const session = `auth_token=${jwt.sign({ id: 1, username: "browser" }, secret, { expiresIn: "1h" })}; csrf_token=${csrf}`;
const STYLESHEET = "body { color: rebeccapurple; }\n";
let resources;
let server;

beforeAll(async () => {
	// An installation's files, with a stylesheet of the operator's own.
	resources = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-resources-"));
	for (const folder of ["public", "assets", "vendor"]) {
		fs.cpSync(path.join(__dirname, "../../src", folder), path.join(resources, folder), { recursive: true });
	}
	fs.writeFileSync(path.join(resources, "public/dusk.css"), STYLESHEET);
	server = await startServer("browsing-server.cjs", "browsing-test", {
		JWT_SECRET_KEY: secret,
		REDDONT_RESOURCES: resources,
		REDDONT_THEME: "dusk",
	});
}, 15000);

afterAll(async () => {
	await server?.stop();
	fs.rmSync(resources, { recursive: true, force: true });
});

function send(route, { headers, ...options } = {}) {
	return fetch(server.baseUrl + route, { redirect: "manual", headers: { Cookie: session, "Accept-Encoding": "identity", ...headers }, ...options });
}

function post(route, body, headers) {
	return send(route, { method: "POST", body, headers: { "X-CSRF-Token": csrf, "Content-Type": "application/json", ...headers } });
}

describe("files", () => {
	test("include the operator's own stylesheet, which every page then uses", async () => {
		const address = (await (await send("/subs")).text()).match(/href="(\/dusk\.css\?v=[0-9a-f]{12})"/)?.[1];
		const file = await send(address);

		expect(await file.text()).toBe(STYLESHEET);
		expect(file.headers.get("content-type")).toBe("text/css; charset=utf-8");
		expect(file.headers.get("cache-control")).toBe("public, max-age=31536000, immutable");
	});

	test("are sent again only once they've changed", async () => {
		const whole = await send("/dusk.css");
		const [etag, modified] = ["etag", "last-modified"].map((name) => whole.headers.get(name));
		const earlier = new Date(Date.parse(modified) - 60000).toUTCString();
		const status = async (headers) => (await send("/dusk.css", { headers })).status;

		expect(await status({ "If-None-Match": etag })).toBe(304);
		expect(await status({ "If-None-Match": '"other"' })).toBe(200);
		expect(await status({ "If-Modified-Since": modified })).toBe(304);
		expect(await status({ "If-Modified-Since": earlier })).toBe(200);
		// A reload asks for the file whatever the browser has.
		expect(await status({ "If-None-Match": etag, "Cache-Control": "no-cache" })).toBe(200);
		expect(await status({ "If-Match": etag })).toBe(200);
		expect(await status({ "If-Match": '"other"' })).toBe(412);
		expect(await status({ "If-Unmodified-Since": modified })).toBe(200);
		expect(await status({ "If-Unmodified-Since": earlier })).toBe(412);
	});

	test("are sent in part to a browser that has the rest", async () => {
		const whole = await send("/dusk.css");
		const [etag, modified] = ["etag", "last-modified"].map((name) => whole.headers.get(name));
		const earlier = new Date(Date.parse(modified) - 60000).toUTCString();
		const part = async (headers) => {
			const response = await send("/dusk.css", { headers: { Range: "bytes=5-9", ...headers } });
			return [response.status, response.headers.get("content-range"), await response.text()];
		};
		const all = [200, null, STYLESHEET];
		const some = [206, `bytes 5-9/${STYLESHEET.length}`, STYLESHEET.slice(5, 10)];

		expect(await part()).toEqual(some);
		expect(await part({ "If-Range": etag })).toEqual(some);
		expect(await part({ "If-Range": modified })).toEqual(some);
		expect(await part({ "If-Range": '"other"' })).toEqual(all);
		expect(await part({ "If-Range": earlier })).toEqual(all);
		expect(await part({ Range: "bytes=-0" })).toEqual([416, `bytes */${STYLESHEET.length}`, ""]);
	});

	test("answer HEAD with their size and no contents", async () => {
		const response = await send("/dusk.css", { method: "HEAD" });

		expect(response.status).toBe(200);
		expect(response.headers.get("content-length")).toBe(String(STYLESHEET.length));
		expect(await response.text()).toBe("");
	});
});

describe("pages", () => {
	test("are sent again only once they've changed", async () => {
		const page = await send("/subs");
		const etag = page.headers.get("etag");
		const again = await send("/subs", { headers: { "If-None-Match": etag } });

		expect(etag).toMatch(/^W\/"[0-9a-f]+-/);
		expect(again.status).toBe(304);
		expect(again.headers.has("content-type")).toBe(false);
		expect(await again.text()).toBe("");
	});

	test("answer HEAD with their size and no contents", async () => {
		const response = await send("/subs", { method: "HEAD" });

		expect(response.status).toBe(200);
		expect(Number(response.headers.get("content-length"))).toBeGreaterThan(1000);
		expect(await response.text()).toBe("");
	});

	test("exist only where reddont has one", async () => {
		for (const route of ["/nowhere", "/r//hot", "/comments/abc/def/ghi/jkl"]) {
			const response = await send(route);
			expect(response.status, route).toBe(404);
			expect(await response.text(), route).toContain(`Cannot GET ${route}`);
		}
		expect((await post("/nowhere", "{}")).status).toBe(404);
		const put = await send("/subs", { method: "PUT", headers: { "X-CSRF-Token": csrf } });
		expect(put.status).toBe(404);
		expect(await put.text()).toContain("Cannot PUT /subs");
	});

	test("that fail say only that they did", async () => {
		await withLockedDatabase(server.dataDir, async () => {
			const response = await post("/subscribe", JSON.stringify({ subreddit: "test" }), { Cookie: `csrf_token=${csrf}` });
			expect(response.status).toBe(302);
			const failed = await send("/register");
			expect(failed.status).toBe(500);
			expect(await failed.text()).toContain("<pre>Internal Server Error</pre>");
		});
		await server.waitForLog("[ERROR] GET /register failed database is locked");
	});
});

describe("bodies", () => {
	test("reddont can't read are refused", async () => {
		for (const [status, body, headers] of [
			[400, "{", {}],
			[400, "7", {}],
			[413, `{"subreddit":"${"x".repeat(200 * 1024)}"}`, {}],
			[415, "{}", { "Content-Encoding": "gzip" }],
		]) {
			expect((await post("/subscribe", body, headers)).status, body.slice(0, 20)).toBe(status);
		}
		// These have no community to subscribe to.
		for (const [body, type] of [["", "application/json"], ["test", "text/plain"]]) {
			expect(await (await post("/subscribe", body, { "Content-Type": type })).text()).toBe("Invalid subreddit");
		}
	});
});

test("a client past its budget waits for the next window", async () => {
	const limited = await startServer("browsing-server.cjs", "browsing-test", { RATE_LIMIT: "2" });
	try {
		const answers = [];
		for (let i = 0; i < 3; i++) answers.push(await fetch(`${limited.baseUrl}/login`));

		expect(answers.map(({ status }) => status)).toEqual([200, 200, 429]);
		expect(answers.map(({ headers }) => headers.get("ratelimit-remaining"))).toEqual(["1", "0", "0"]);
		expect(await answers[2].text()).toStartWith("Too many requests");
		expect(Number(answers[2].headers.get("retry-after"))).toBeWithin(1, 901);
		// The files a page needs don't count.
		expect((await fetch(`${limited.baseUrl}/styles.css`)).status).toBe(200);
	} finally {
		await limited.stop();
	}
}, 15000);
