const { afterAll, beforeAll, describe, expect, test } = require("bun:test");
const { Database } = require("bun:sqlite");
const fs = require("node:fs");
const path = require("node:path");
const jwt = require("jsonwebtoken");
const { responseCookies, startServer, whilePaused, withFailingWrites, withLockedDatabase } = require("../test-support/server.cjs");

// The tests run in order and build on the accounts created by earlier ones.
const secret = "isolated-accounts-test-session-secret";
const csrf = "isolated-csrf-token-for-account-tests";
const realFetch = globalThis.fetch;
let server;
let db;

beforeAll(async () => {
	server = await startServer("accounts-server.cjs", "accounts-test", {
		JWT_SECRET_KEY: secret,
		REMOTE_HEADER_LOGIN: "true",
		REVERSE_PROXY_WHITELIST: "203.0.113.10",
		// Away from UTC, where SQLite's timestamps are, so reading one as
		// local time shows.
		TZ: "America/New_York",
	});
	db = new Database(path.join(server.dataDir, "reddont.db"));
}, 15000);

afterAll(async () => {
	db?.close();
	await server?.stop();
});

function user(username) {
	return db.query("SELECT * FROM users WHERE username = ?").get(username);
}

function sessionFor(username) {
	return jwt.sign({ id: user(username).id, username }, secret, { expiresIn: "1h" });
}

// A browser-style request: the CSRF cookie, an optional session, and form
// fields for a POST. `cookie` replaces the whole Cookie header.
function request(route, { token, fields, headers = {}, cookie } = {}) {
	return realFetch(server.baseUrl + route, {
		method: fields ? "POST" : "GET",
		headers: {
			Cookie: cookie ?? [`csrf_token=${csrf}`, token && `auth_token=${token}`].filter(Boolean).join("; "),
			...headers,
		},
		body: fields ? new URLSearchParams({ _csrf: csrf, ...fields }) : undefined,
		redirect: "manual",
	});
}

function redirectTarget(response) {
	expect(response.status).toBe(302);
	const location = new URL(response.headers.get("location"), "http://reddont.test");
	return { path: location.pathname, ...Object.fromEntries(location.searchParams) };
}

describe("registration", () => {
	test("the first account needs no invite and becomes the admin", async () => {
		expect(await (await request("/register")).text()).toContain('<button type="submit">register</button>');

		const response = await request("/register", {
			fields: { username: "owner", password: "owner-password", confirm_password: "owner-password" },
		});
		expect(redirectTarget(response)).toEqual({ path: "/" });
		expect(jwt.verify(responseCookies(response).auth_token.value, secret).username).toBe("owner");
		const owner = user("owner");
		expect(owner.isAdmin).toBe(1);
		expect(await Bun.password.verify("owner-password", owner.password_hash)).toBe(true);
		// The settings every release has used.
		expect(owner.password_hash).toStartWith("$argon2id$v=19$m=65536,t=2,p=1$");
	});

	test("later accounts need an invite", async () => {
		for (const [route, message] of [
			["/register", "this instance requires an invite"],
			["/register?token=unknown", "this invite token is invalid"],
		]) {
			const html = await (await request(route)).text();
			expect(html).toContain(message);
			expect(html).toMatch(/<button type="submit" disabled[^>]*>/);
		}
		const refused = await request("/register", {
			fields: { username: "uninvited", password: "pw", confirm_password: "pw" },
		});
		expect(await refused.text()).toContain("this instance requires an invite");
		expect(user("uninvited")).toBeNull();
	});

	test("an invite registers exactly one account", async () => {
		const owner = sessionFor("owner");
		expect(redirectTarget(await request("/create-invite", { token: owner, fields: {} }))).toEqual({ path: "/dashboard" });
		const invite = db.query("SELECT * FROM invites ORDER BY id DESC").get();
		expect(invite.token).toMatch(/^[0-9a-f]{32}$/);
		expect(invite.createdBy).toBe(user("owner").id);
		const dashboard = await (await request("/dashboard", { token: owner })).text();
		expect(dashboard).toContain(`href="/register?token=${invite.token}"`);
		expect(dashboard).toMatch(/<td>[0-9]s ago<\/td><td>unclaimed<\/td>/);

		const route = `/register?token=${invite.token}`;
		for (const [fields, status, message] of [
			[{ username: "reader", password: "pw" }, 400, "All fields are required"],
			[{ username: "reader", password: "pw", confirm_password: "other" }, 200, "passwords do not match, try again"],
			[{ username: "owner", password: "pw", confirm_password: "pw" }, 200, "user by the name &quot;owner&quot; exists"],
		]) {
			const response = await request(route, { fields });
			expect(response.status).toBe(status);
			expect(await response.text()).toContain(message);
		}
		expect(db.query("SELECT usedAt FROM invites WHERE id = ?").get(invite.id).usedAt).toBeNull();

		const response = await request(route, {
			fields: { username: "reader", password: "reader-password", confirm_password: "reader-password" },
		});
		expect(redirectTarget(response)).toEqual({ path: "/" });
		expect(user("reader").isAdmin).toBe(0);
		expect(db.query("SELECT usedAt FROM invites WHERE id = ?").get(invite.id).usedAt).not.toBeNull();

		for (const fields of [undefined, { username: "second", password: "pw", confirm_password: "pw" }]) {
			expect(await (await request(route, { fields })).text()).toContain("this invite has been claimed");
		}
		expect(user("second")).toBeNull();
	});

	test("an invite someone else uses first registers nobody", async () => {
		await request("/create-invite", { token: sessionFor("owner"), fields: {} });
		const invite = db.query("SELECT id, token FROM invites ORDER BY id DESC").get();
		const fields = { username: "slower", password: "pw", confirm_password: "pw" };
		const response = await whilePaused(server.dataDir, "password", () => request(`/register?token=${invite.token}`, { fields }), async () => {
			db.query("UPDATE invites SET usedAt = CURRENT_TIMESTAMP WHERE id = ?").run(invite.id);
		});
		expect(await response.text()).toContain("this invite has been claimed");
		expect(user("slower")).toBeNull();
	});

	test("only admins create invites, with a form", async () => {
		const owner = sessionFor("owner");
		const count = () => db.query("SELECT COUNT(*) AS count FROM invites").get().count;
		const before = count();
		expect(await (await request("/dashboard", { token: owner })).text()).toContain(
			`<form class="invite-create" action="/create-invite" method="POST"><input type="hidden" name="_csrf" value="${csrf}">`,
		);

		// The session cookie comes along on a link from another site, but a
		// link can't make an invite, and neither can a form without the token.
		expect((await request("/create-invite", { token: owner })).status).toBe(404);
		const forged = await realFetch(`${server.baseUrl}/create-invite`, {
			method: "POST",
			headers: { Cookie: `auth_token=${owner}` },
			body: new URLSearchParams({ _csrf: csrf }),
			redirect: "manual",
		});
		expect(forged.status).toBe(403);
		expect(await forged.text()).toBe("Invalid CSRF token");

		const refused = await request("/create-invite", { token: sessionFor("reader"), fields: {} });
		expect(refused.status).toBe(403);
		expect(await refused.text()).toBe("Only admins can access this route.");
		expect(count()).toBe(before);
	});

	test("only admins and an invite's creator delete it, with a form", async () => {
		const owner = sessionFor("owner");
		const reader = sessionFor("reader");
		const newestInvite = () => db.query("SELECT id FROM invites ORDER BY id DESC").get().id;
		const exists = (id) => db.query("SELECT id FROM invites WHERE id = ?").get(id) !== null;
		const remove = (id, token) => request(`/delete-invite/${id}`, { token, fields: {} });

		await request("/create-invite", { token: owner, fields: {} });
		const owners = newestInvite();
		expect(await (await request("/dashboard", { token: owner })).text()).toContain(
			`<form class="invite-delete" action="/delete-invite/${owners}" method="POST"><input type="hidden" name="_csrf" value="${csrf}">`,
		);
		// A link can't delete one.
		expect((await request(`/delete-invite/${owners}`, { token: owner })).status).toBe(404);
		expect(exists(owners)).toBe(true);

		const refused = await remove(owners, reader);
		expect(refused.status).toBe(403);
		expect(await refused.text()).toBe("Only admins and the invite's creator can delete it.");
		expect(exists(owners)).toBe(true);
		expect(await (await request("/dashboard", { token: reader })).text()).not.toContain("invite-table");

		// An admin who made an invite and then lost the role still sees and
		// deletes it, and only it.
		db.query("UPDATE users SET isAdmin = 1 WHERE username = 'reader'").run();
		await request("/create-invite", { token: reader, fields: {} });
		const readers = newestInvite();
		db.query("UPDATE users SET isAdmin = 0 WHERE username = 'reader'").run();
		const dashboard = await (await request("/dashboard", { token: reader })).text();
		expect(dashboard).toContain(`action="/delete-invite/${readers}"`);
		expect(dashboard).not.toContain(`action="/delete-invite/${owners}"`);
		expect(dashboard).not.toContain('action="/create-invite"');
		expect(redirectTarget(await remove(readers, reader))).toEqual({ path: "/dashboard" });
		expect(exists(readers)).toBe(false);

		// Admins delete anyone's.
		expect(redirectTarget(await remove(owners, owner))).toEqual({ path: "/dashboard" });
		expect(exists(owners)).toBe(false);
		expect((await remove(owners, owner)).status).toBe(404);
	});
});

describe("password login", () => {
	const owner = { username: "owner", password: "owner-password" };

	test("signs in and returns to the requested page", async () => {
		const route = `/login?redirect=${encodeURIComponent("/r/test?sort=new")}`;
		expect(await (await request(route)).text()).toContain('action="/login?redirect=%2Fr%2Ftest%3Fsort%3Dnew" method="post"');

		const response = await request(route, { fields: owner });
		expect(response.headers.get("location")).toBe("/r/test?sort=new");
		const { auth_token } = responseCookies(response);
		expect(jwt.verify(auth_token.value, secret)).toMatchObject({ id: user("owner").id, username: "owner" });
		expect(auth_token.attributes).toEqual(
			expect.arrayContaining(["max-age=432000", "path=/", "httponly", "samesite=lax"]),
		);
		// REDDONT_DISABLE_SSL serves plain HTTP, where a Secure cookie would never return.
		expect(auth_token.attributes).not.toContain("secure");
	});

	test("never redirects off the site", async () => {
		// URL parsing drops the tab in "/\t/", which leaves a "//" host reference.
		for (const redirect of ["//elsewhere.example/", "https://elsewhere.example/", "/\\elsewhere.example", "/\t/elsewhere.example/account", "javascript:alert(1)"]) {
			const response = await request(`/login?redirect=${encodeURIComponent(redirect)}`, { fields: owner });
			expect(response.headers.get("location")).toBe("/");
		}
		const repeated = await request("/login?redirect=%2Fsubs&redirect=%2F%2Felsewhere.example", { fields: owner });
		expect(repeated.headers.get("location")).toBe("/subs");
	});

	test("rejects missing and wrong credentials", async () => {
		for (const [fields, message] of [
			[{}, "Both username and password are required."],
			[{ username: "owner", password: "wrong-password" }, "Invalid credentials, try again."],
			[{ username: "nobody", password: "owner-password" }, "Invalid credentials, try again."],
		]) {
			const response = await request("/login", { fields });
			expect(response.status).toBe(200);
			expect(await response.text()).toContain(message);
			expect(responseCookies(response).auth_token).toBeUndefined();
		}
	});

	test("signs in with a password hashed by an earlier release, in any script", async () => {
		// What Bun.password.hash("correct horse") returned.
		const stored = fs.readFileSync(path.join(__dirname, "../fixtures/bun-password-hash.txt"), "utf8").trim();
		for (const [username, hash, password, wrong] of [
			["veteran", stored, "correct horse", "correct horsE"],
			["accented", await Bun.password.hash("pa55 w\u00f6rd"), "pa55 w\u00f6rd", "pa55 word"],
		]) {
			db.query("INSERT INTO users (username, password_hash) VALUES (?, ?)").run(username, hash);
			const refused = await request("/login", { fields: { username, password: wrong } });
			expect(await refused.text()).toContain("Invalid credentials, try again.");
			expect(redirectTarget(await request("/login", { fields: { username, password } }))).toEqual({ path: "/" });
		}

		// A stored hash that isn't one matches nothing.
		db.query("INSERT INTO users (username, password_hash) VALUES ('damaged', 'not a hash')").run();
		const damaged = await request("/login", { fields: { username: "damaged", password: "not a hash" } });
		expect(damaged.status).toBe(200);
		expect(await damaged.text()).toContain("Invalid credentials, try again.");
	});

	test("stops checking a username's password after ten failed sign-ins from one address", async () => {
		db.query("INSERT INTO users (username, password_hash) VALUES ('guarded', ?)").run(
			await Bun.password.hash("guarded-password"),
		);
		for (let guess = 0; guess < 10; guess += 1) {
			const response = await request("/login", { fields: { username: "guarded", password: `guess-${guess}` } });
			expect(response.status).toBe(200);
			expect(await response.text()).toContain("Invalid credentials, try again.");
		}

		// Past the limit even the right password goes unchecked.
		const refused = await request("/login", { fields: { username: "guarded", password: "guarded-password" } });
		expect(refused.status).toBe(429);
		expect(await refused.text()).toContain("Too many failed sign-ins. Try again in 15 minutes.");
		expect(responseCookies(refused).auth_token).toBeUndefined();

		// Other accounts still sign in from the same address.
		expect((await request("/login", { fields: owner })).headers.get("location")).toBe("/");
		await server.waitForLog('[WARN] Failed sign-in for user "guarded" from 127.0.0.1');
		await server.waitForLog('[WARN] Refused sign-in for user "guarded" from 127.0.0.1: too many failed sign-ins');
	});

	test("takes a client's address from X-Forwarded-For only from a listed proxy", async () => {
		const failFrom = (peer, forwardedFor) =>
			request("/login", {
				fields: { username: "proxied", password: "wrong" },
				headers: { "X-Test-Peer": peer, "X-Forwarded-For": forwardedFor },
			});

		expect((await failFrom("203.0.113.10", "198.51.100.7")).status).toBe(200);
		await server.waitForLog('Failed sign-in for user "proxied" from 198.51.100.7');
		expect((await failFrom("192.0.2.50", "198.51.100.8")).status).toBe(200);
		await server.waitForLog('Failed sign-in for user "proxied" from 192.0.2.50');
		expect(server.log()).not.toContain("198.51.100.8");
	});

	test("ignores form fields that aren't text", async () => {
		const response = await realFetch(`${server.baseUrl}/login`, {
			method: "POST",
			headers: { Cookie: `csrf_token=${csrf}`, "Content-Type": "application/x-www-form-urlencoded" },
			body: `_csrf=${csrf}&username[]=owner&password[]=owner-password`,
			redirect: "manual",
		});
		expect(response.status).toBe(200);
		expect(await response.text()).toContain("Both username and password are required.");
		expect(responseCookies(response).auth_token).toBeUndefined();
	});

	test("sends a signed-in reader home and signs them out", async () => {
		expect(redirectTarget(await request("/login", { token: sessionFor("owner") }))).toEqual({ path: "/" });

		const response = await request("/logout", { token: sessionFor("owner") });
		expect(redirectTarget(response)).toEqual({ path: "/login" });
		expect(responseCookies(response).auth_token.value).toBe("");
	});
});

describe("sessions", () => {
	test("an expired session asks the reader to sign in again", async () => {
		const token = jwt.sign({ id: user("owner").id, exp: Math.floor(Date.now() / 1000) - 60 }, secret);
		for (const route of ["/subs", "/users/1/edit"]) {
			const response = await request(route, { token });
			expect(redirectTarget(response)).toEqual({ path: "/login", redirect: route, message: "session-expired" });
			expect(responseCookies(response).auth_token.value).toBe("");
		}
		const login = await request("/login", { token });
		expect(await login.text()).toContain("Session expired");
		expect(responseCookies(login).auth_token.value).toBe("");
	});

	test("a session signed with another key is discarded", async () => {
		const token = jwt.sign({ id: user("owner").id }, "another-secret");
		for (const route of ["/subs", "/users/1/edit"]) {
			const response = await request(route, { token });
			expect(redirectTarget(response)).toEqual({ path: "/login", redirect: route });
			expect(responseCookies(response).auth_token.value).toBe("");
		}
		const login = await request("/login", { token });
		expect(login.status).toBe(200);
		expect(responseCookies(login).auth_token.value).toBe("");
	});

	test("a session for a removed account ends", async () => {
		const token = jwt.sign({ id: 9999, username: "removed" }, secret);
		expect(redirectTarget(await request("/subs", { token }))).toEqual({
			path: "/login",
			redirect: "/subs",
			message: "user-not-found",
		});
		expect(redirectTarget(await request("/users/1/edit", { token }))).toEqual({
			path: "/login",
			redirect: "/users/1/edit",
			message: "user-not-found",
		});
		expect(await (await request("/login", { token })).text()).toContain("User not found.");
	});

	test("a session without an account id is matched by username", async () => {
		const token = jwt.sign({ username: "owner" }, secret);
		expect((await request("/subs", { token })).status).toBe(200);
	});

	test("a session that names nobody ends", async () => {
		const response = await request("/subs", { token: jwt.sign({}, secret) });
		expect(redirectTarget(response)).toEqual({ path: "/login", message: "user-not-found", redirect: "/subs" });
	});

	test("anonymous visitors go to login with the page they wanted", async () => {
		for (const route of ["/subs", "/users/1/edit"]) {
			expect(redirectTarget(await request(route))).toEqual({ path: "/login", redirect: route });
		}
	});
});

describe("remote header sign-in", () => {
	test("creates an account for the user a trusted proxy names", async () => {
		const response = await request("/login?redirect=%2Fsubs", {
			headers: { "Remote-User": "proxied", "Remote-Groups": "staff, admin" },
		});
		expect(redirectTarget(response)).toEqual({ path: "/subs" });
		expect(jwt.verify(responseCookies(response).auth_token.value, secret).username).toBe("proxied");
		expect(user("proxied")).toMatchObject({ isAdmin: 1, groups: '["staff","admin"]' });
	});

	test("keeps the admin flag in step with the proxy's groups", async () => {
		await request("/login", { headers: { "Remote-User": "proxied", "Remote-Groups": "staff" } });
		expect(user("proxied")).toMatchObject({ isAdmin: 0, groups: '["staff"]' });

		const token = sessionFor("proxied");
		expect((await request("/create-invite", { token, fields: {}, headers: { "Remote-Groups": "staff,admin" } })).status).toBe(302);
		expect(user("proxied")).toMatchObject({ isAdmin: 1, groups: '["staff","admin"]' });

		expect((await request("/subs", { token, headers: { "Remote-Groups": "staff" } })).status).toBe(200);
		expect(user("proxied")).toMatchObject({ isAdmin: 0, groups: '["staff"]' });
		expect((await request("/create-invite", { token, fields: {} })).status).toBe(403);
	});

	test("leaves an account alone while its groups stay the same", async () => {
		const before = user("proxied");
		const token = sessionFor("proxied");
		await withFailingWrites(server.dataDir, "UPDATE", "users", async () => {
			expect((await request("/subs", { token, headers: { "Remote-Groups": "staff, staff" } })).status).toBe(200);
		});
		expect(user("proxied")).toEqual(before);
	});

	test("treats a missing groups header as no admin rights and no group change", async () => {
		const response = await request("/login", { headers: { "Remote-User": "ungrouped" } });
		expect(redirectTarget(response)).toEqual({ path: "/" });
		expect(user("ungrouped")).toMatchObject({ isAdmin: 0, groups: "[]" });

		await request("/login", { headers: { "Remote-User": "proxied" } });
		expect(user("proxied")).toMatchObject({ isAdmin: 0, groups: '["staff"]' });
	});

	test("shows the login form when the proxy names no user", async () => {
		for (const headers of [{}, { "Remote-User": "  " }]) {
			const response = await request("/login", { headers });
			expect(response.status).toBe(200);
			expect(await response.text()).toContain('name="password"');
		}
	});

	test("ignores the header from an address that is not a trusted proxy", async () => {
		const response = await request("/login?redirect=%2Fsubs", {
			headers: { "Remote-User": "spoofed", "Remote-Groups": "admin", "X-Test-Peer": "198.51.100.7" },
		});
		expect(response.status).toBe(200);
		expect(await response.text()).toContain('name="password"');
		expect(responseCookies(response).auth_token).toBeUndefined();
		expect(user("spoofed")).toBeNull();
	});

	test("accepts the header from a whitelisted proxy, including an IPv4-mapped address", async () => {
		for (const [peer, username] of [["203.0.113.10", "via-proxy"], ["::ffff:203.0.113.10", "via-mapped-proxy"]]) {
			const response = await request("/login", { headers: { "Remote-User": username, "X-Test-Peer": peer } });
			expect(redirectTarget(response)).toEqual({ path: "/" });
			expect(jwt.verify(responseCookies(response).auth_token.value, secret).username).toBe(username);
		}
	});

	test("changes admin rights only for groups from a trusted address", async () => {
		const token = sessionFor("proxied");
		const untrusted = await request("/create-invite", {
			token,
			fields: {},
			headers: { "Remote-Groups": "staff,admin", "X-Test-Peer": "198.51.100.7" },
		});
		expect(untrusted.status).toBe(403);
		expect(user("proxied")).toMatchObject({ isAdmin: 0, groups: '["staff"]' });

		await request("/subs", { token, headers: { "Remote-Groups": "staff,admin", "X-Test-Peer": "203.0.113.10" } });
		expect(user("proxied")).toMatchObject({ isAdmin: 1, groups: '["staff","admin"]' });
		await request("/subs", { token, headers: { "Remote-Groups": "staff" } });
	});
});

describe("preferences", () => {
	test("saves display preferences and treats unchecked boxes as off", async () => {
		const token = sessionFor("reader");
		const collapseBox = 'id="pref-follow-reddit-collapse" name="followRedditCollapse" value="1"';
		// Folding the comments Reddit folds is on until the reader turns it off.
		expect(user("reader").followRedditCollapse).toBe(1);
		expect(await (await request("/dashboard", { token })).text()).toContain(`${collapseBox} checked`);

		const response = await request("/update-preferences", {
			token,
			fields: { infiniteScroll: "1", useClassicLayout: "1", themePreference: "dark", highResThumbnails: "1", showNsfwThumbnails: "1", enableSaving: "1", followRedditCollapse: "1" },
		});
		expect(redirectTarget(response)).toEqual({ path: "/dashboard" });
		expect(user("reader")).toMatchObject({
			infiniteScroll: 1,
			useClassicLayout: 1,
			themePreference: "dark",
			highResThumbnails: 1,
			showNsfwThumbnails: 1,
			enableSaving: 1,
			followRedditCollapse: 1,
		});

		await request("/update-preferences", { token, fields: {} });
		expect(user("reader")).toMatchObject({
			infiniteScroll: 0,
			useClassicLayout: 0,
			themePreference: "auto",
			highResThumbnails: 0,
			showNsfwThumbnails: 0,
			enableSaving: 0,
			followRedditCollapse: 0,
		});
		expect(await (await request("/dashboard", { token })).text()).toContain(`${collapseBox} aria-describedby`);
	});

	test("rejects an unusable Reddit credential without saving anything", async () => {
		const response = await request("/update-preferences", {
			token: sessionFor("reader"),
			fields: { themePreference: "light", redditAuthCredential: "not a credential", redditAuthType: "auto" },
		});
		expect(redirectTarget(response)).toEqual({ path: "/dashboard", message: "reddit-credential-invalid" });
		expect(user("reader")).toMatchObject({ themePreference: "auto", redditAuthHeaders: null });
	});

	test("the dashboard opens with an unreadable stored credential", async () => {
		db.query("UPDATE users SET redditAuthHeaders = ? WHERE username = 'reader'").run('{"cookie":"invalid"}');
		const response = await request("/dashboard", { token: sessionFor("reader") });

		expect(response.status).toBe(200);
		expect(await response.text()).toContain("Current: not configured");
		db.query("UPDATE users SET redditAuthHeaders = NULL WHERE username = 'reader'").run();
	});
});

describe("API keys", () => {
	function whoami(key) {
		return realFetch(`${server.baseUrl}/api/v1/whoami`, { headers: { "X-API-Key": key } });
	}

	test("a reader can generate, rotate, and revoke their key", async () => {
		const token = sessionFor("reader");
		expect(redirectTarget(await request("/api-key/regenerate", { token, fields: {} }))).toEqual({
			path: "/dashboard",
			message: "api-key-regenerated",
		});
		const first = user("reader").apiKey;
		expect(first).toStartWith("reddont_");
		expect(await (await whoami(first)).json()).toMatchObject({ username: "reader", isAdmin: false });
		expect(await (await request("/dashboard", { token })).text()).toContain(`value="${first}"`);
		expect(await (await request("/dashboard?message=api-key-regenerated", { token })).text()).toContain(
			"API key regenerated",
		);

		await request("/api-key/regenerate", { token, fields: {} });
		const second = user("reader").apiKey;
		expect(second).not.toBe(first);
		expect((await whoami(first)).status).toBe(401);
		expect((await whoami(second)).status).toBe(200);

		expect(redirectTarget(await request("/api-key/revoke", { token, fields: {} }))).toEqual({
			path: "/dashboard",
			message: "api-key-revoked",
		});
		expect(user("reader").apiKey).toBeNull();
		expect((await whoami(second)).status).toBe(401);
	});
});

describe("request handling", () => {
	test("ignores malformed and unrelated cookies", async () => {
		const token = sessionFor("owner");
		const response = await request("/subs", {
			cookie: `=orphan; __proto__=polluted; constructor=x; bad name=x; theme=dark; flag; auth_token=${token}`,
		});
		expect(response.status).toBe(200);

		const garbled = await request("/subs", { cookie: "auth_token=%E0%A4%A" });
		expect(redirectTarget(garbled)).toEqual({ path: "/login", redirect: "/subs" });
	});

	test("rejects form posts without a matching CSRF token", async () => {
		const token = sessionFor("owner");
		for (const cookie of [`auth_token=${token}`, `auth_token=${token}; csrf_token=${"x".repeat(40)}`]) {
			const response = await realFetch(`${server.baseUrl}/update-preferences`, {
				method: "POST",
				headers: { Cookie: cookie },
				body: new URLSearchParams({ _csrf: csrf, themePreference: "dark" }),
				redirect: "manual",
			});
			expect(response.status).toBe(403);
		}
		expect(user("owner").themePreference).toBe("auto");
	});

	test("pages show only their own notes, named by code, never text from the address", async () => {
		const token = sessionFor("owner");
		const login = await (await request("/login?message=oidc-failed")).text();
		expect(login).toContain("OIDC login failed");
		expect(login).not.toContain("oidc-failed");

		for (const message of ["Your session ended. Sign in again at elsewhere.example", "constructor", "__proto__"]) {
			const query = `?message=${encodeURIComponent(message)}`;
			for (const html of [
				await (await request(`/login${query}`)).text(),
				await (await request(`/dashboard${query}`, { token })).text(),
			]) {
				expect(html).not.toContain(message);
				expect(html).not.toContain("error-message");
			}
		}
	});

	test("explains that single sign-on is not configured", async () => {
		for (const route of ["/auth/oidc/login", "/auth/oidc/callback?code=code&state=state"]) {
			expect(redirectTarget(await request(route))).toEqual({
				path: "/login",
				bypass_oidc: "true",
				message: "oidc-not-configured",
			});
		}
	});
});

describe("database failures", () => {
	test("signed-in pages keep the session and explain a locked database", async () => {
		const token = sessionFor("owner");
		await withLockedDatabase(server.dataDir, async () => {
			for (const route of ["/subs", "/users/1/edit"]) {
				const response = await request(route, { token });
				expect(redirectTarget(response)).toEqual({ path: "/login", message: "database-error" });
				expect(responseCookies(response).auth_token).toBeUndefined();
			}
			const login = await request("/login", { token });
			expect(login.status).toBe(200);
			expect(await login.text()).toContain("Database error.");

			const api = await realFetch(`${server.baseUrl}/api/v1/whoami`, { headers: { "X-API-Key": "reddont_locked" } });
			expect(api.status).toBe(500);
			expect(await api.json()).toEqual({ error: "internal_error", message: "Failed to validate API key." });
		});
		expect((await request("/subs", { token })).status).toBe(200);
	});

	test("settings report a failed save and keep the saved values", async () => {
		const token = sessionFor("reader");
		await request("/api-key/regenerate", { token, fields: {} });
		const { apiKey, themePreference } = user("reader");

		await withFailingWrites(server.dataDir, "UPDATE", "users", async () => {
			for (const [route, message] of [
				["/api-key/regenerate", "api-key-regenerate-failed"],
				["/api-key/revoke", "api-key-revoke-failed"],
				["/update-preferences", "preferences-failed"],
			]) {
				const response = await request(route, { token, fields: { themePreference: "dark" } });
				expect(redirectTarget(response)).toEqual({ path: "/dashboard", message });
			}
		});
		expect(user("reader")).toMatchObject({ apiKey, themePreference });
	});

	test("invites and registration report failures and leave invites unchanged", async () => {
		const owner = sessionFor("owner");
		await request("/create-invite", { token: owner, fields: {} });
		const invites = () => db.query("SELECT id, usedAt FROM invites ORDER BY id").all();
		const before = invites();
		const invite = db.query("SELECT id, token FROM invites ORDER BY id DESC").get();

		await withFailingWrites(server.dataDir, "INSERT", "invites", async () => {
			expect(await (await request("/create-invite", { token: owner, fields: {} })).text()).toBe("failed to create invite");
		});
		await withFailingWrites(server.dataDir, "DELETE", "invites", async () => {
			expect(await (await request(`/delete-invite/${invite.id}`, { token: owner, fields: {} })).text()).toBe(
				"failed to delete invite",
			);
		});
		await withFailingWrites(server.dataDir, "UPDATE", "invites", async () => {
			const response = await request(`/register?token=${invite.token}`, {
				fields: { username: "latecomer", password: "pw", confirm_password: "pw" },
			});
			expect(await response.text()).toContain("error registering user, try again later");
		});
		expect(invites()).toEqual(before);
		expect(user("latecomer")).toBeNull();
	});

	test("header sign-in reports an account it could not create", async () => {
		await withFailingWrites(server.dataDir, "INSERT", "users", async () => {
			const response = await request("/login", { headers: { "Remote-User": "unsaved" } });
			expect(response.status).toBe(200);
			expect(await response.text()).toContain("Error creating account, please try again.");
			expect(responseCookies(response).auth_token).toBeUndefined();
		});
		expect(user("unsaved")).toBeNull();
	});
});
