const { afterAll, afterEach, beforeAll, beforeEach, describe, expect, spyOn, test } = require("bun:test");
const jwt = require("jsonwebtoken");
const { authorizationCode, createFakeIdp, pkceChallenge } = require("./test-support/fake-idp.cjs");
const logger = require("./logger");
const oidc = require("./oidc");

const SETTINGS = [
	"JWT_SECRET_KEY",
	"OIDC_ADMIN_CLAIM",
	"OIDC_ADMIN_VALUE",
	"OIDC_ALLOWED_GROUPS",
	"OIDC_CLIENT_AUTH_METHOD",
	"OIDC_CLIENT_ID",
	"OIDC_CLIENT_SECRET",
	"OIDC_ENABLED",
	"OIDC_GROUP_CLAIM",
	"OIDC_ISSUER_URL",
	"OIDC_REDIRECT_URI",
	"OIDC_SCOPE",
];
const PROVIDER = {
	OIDC_ENABLED: "true",
	OIDC_ISSUER_URL: "https://idp.test",
	OIDC_CLIENT_ID: "reddont",
	OIDC_CLIENT_SECRET: "client-secret",
	OIDC_REDIRECT_URI: "https://reddont.test/auth/oidc/callback",
};
const savedSettings = Object.fromEntries(SETTINGS.map((name) => [name, process.env[name]]));
const realFetch = globalThis.fetch;
let consoleSpies;
let requests;

// Replaces every OIDC setting, so a test only sees the values it names.
function configure(settings = {}) {
	for (const name of SETTINGS) {
		if (settings[name] === undefined) Reflect.deleteProperty(process.env, name);
		else process.env[name] = settings[name];
	}
}

beforeAll(() => {
	// Initialization logs every outcome; keep expected failures out of the test output.
	consoleSpies = ["log", "warn", "error"].map((method) => spyOn(console, method).mockImplementation(() => {}));
});

function useProvider(options = {}) {
	requests = [];
	globalThis.fetch = createFakeIdp({
		clientId: PROVIDER.OIDC_CLIENT_ID,
		clientSecret: PROVIDER.OIDC_CLIENT_SECRET,
		onRequest: (request) => requests.push(request),
		...options,
	}).fetch;
}

beforeEach(() => useProvider());

afterEach(() => {
	globalThis.fetch = realFetch;
	configure({});
});

afterAll(async () => {
	// Leave the shared module disabled for any later test file.
	await oidc.initializeOIDC();
	configure(savedSettings);
	for (const spy of consoleSpies) spy.mockRestore();
});

// Runs the authorization code flow; `forge` alters what the callback presents.
async function signIn(answer = {}, forge = {}) {
	const auth = await oidc.getAuthorizationUrl();
	const code = authorizationCode({
		nonce: auth.nonce,
		codeChallenge: new URL(auth.authorizationUrl).searchParams.get("code_challenge"),
		claims: { sub: "user-1" },
		...answer,
	});
	const result = await oidc.handleCallback(
		{ query: { code, state: auth.state, ...forge.query } },
		{ ...auth, ...forge.checks },
	);
	return { auth, ...result };
}

describe("initializeOIDC", () => {
	test("stays disabled unless switched on and fully configured", async () => {
		configure({ ...PROVIDER, OIDC_ENABLED: "false" });
		expect(await oidc.initializeOIDC()).toBe(false);
		configure({ ...PROVIDER, OIDC_CLIENT_SECRET: " " });
		expect(await oidc.initializeOIDC()).toBe(false);

		expect(oidc.isOIDCEnabled()).toBe(false);
		expect(requests).toEqual([]);
		await expect(oidc.getAuthorizationUrl()).rejects.toThrow("OIDC not enabled");
		await expect(oidc.handleCallback({ query: {} }, { state: "state", nonce: "nonce", code_verifier: "verifier" })).rejects.toThrow("OIDC not enabled");
		expect(await oidc.refreshAccessToken(1)).toBe(false);
	});

	test("records a failed discovery and keeps sign-in disabled", async () => {
		configure({ ...PROVIDER, OIDC_ISSUER_URL: "https://idp.test/missing" });

		expect(await oidc.initializeOIDC()).toBe(false);
		expect(oidc.isOIDCEnabled()).toBe(false);
		expect(requests.map((request) => request.path)).toEqual(["/missing/.well-known/openid-configuration"]);
	});

	test("takes the address of the provider's metadata itself", async () => {
		configure({ ...PROVIDER, OIDC_ISSUER_URL: "https://idp.test/.well-known/openid-configuration" });

		expect(await oidc.initializeOIDC({ jwtKey: "jwt-key" })).toBe(true);
		expect(requests.map((request) => request.path)).toEqual(["/.well-known/openid-configuration"]);
	});

	test("refuses metadata that isn't the provider's own", async () => {
		const logged = spyOn(logger, "error").mockImplementation(() => {});
		try {
			for (const [answer, reason] of [
				[() => Response.json({ issuer: "https://evil.test" }), "discovered metadata issuer does not match the expected issuer"],
				[() => Response.json({}), "the provider's metadata has no issuer"],
				[() => Response.json(["https://idp.test"]), "the provider's answer is not a JSON object"],
			]) {
				configure(PROVIDER);
				globalThis.fetch = async () => answer();
				expect(await oidc.initializeOIDC({ jwtKey: "jwt-key" })).toBe(false);
				expect(logged.mock.calls.at(-1)[1].message).toBe(reason);
			}
			// Nor is it ever asked for over plain HTTP.
			globalThis.fetch = () => { throw new Error("Must not fetch"); };
			configure({ ...PROVIDER, OIDC_ISSUER_URL: "http://idp.test" });
			expect(await oidc.initializeOIDC({ jwtKey: "jwt-key" })).toBe(false);
			expect(logged.mock.calls.at(-1)[1].message).toBe("only requests to HTTPS are allowed");
		} finally {
			logged.mockRestore();
		}
	});

	test("discovers the provider when enabled", async () => {
		configure({ ...PROVIDER, OIDC_ENABLED: "yes" });

		expect(await oidc.initializeOIDC({ jwtKey: "jwt-key" })).toBe(true);
		expect(oidc.isOIDCEnabled()).toBe(true);
		expect(requests.map((request) => request.path)).toEqual(["/.well-known/openid-configuration"]);
	});
});

describe("sign-in", () => {
	beforeEach(async () => {
		configure(PROVIDER);
		expect(await oidc.initializeOIDC({ jwtKey: "jwt-key" })).toBe(true);
	});

	test("starts an authorization code flow with a fresh PKCE challenge", async () => {
		const auth = await oidc.getAuthorizationUrl();
		const url = new URL(auth.authorizationUrl);

		expect(`${url.origin}${url.pathname}`).toBe("https://idp.test/authorize");
		expect(Object.fromEntries(url.searchParams)).toEqual({
			client_id: "reddont",
			response_type: "code",
			scope: "openid profile email",
			redirect_uri: "https://reddont.test/auth/oidc/callback",
			state: auth.state,
			nonce: auth.nonce,
			code_challenge: pkceChallenge(auth.code_verifier),
			code_challenge_method: "S256",
		});

		const next = await oidc.getAuthorizationUrl();
		expect(next.state).not.toBe(auth.state);
		expect(next.nonce).not.toBe(auth.nonce);
		expect(next.code_verifier).not.toBe(auth.code_verifier);
	});

	test("requests the configured scope", async () => {
		process.env.OIDC_SCOPE = "openid groups offline_access";
		const { authorizationUrl } = await oidc.getAuthorizationUrl();

		expect(new URL(authorizationUrl).searchParams.get("scope")).toBe("openid groups offline_access");
	});

	test("exchanges the code and fills in claims the ID token leaves out from userinfo", async () => {
		const { auth, claims, tokenSet } = await signIn({
			claims: { sub: "user-1", preferred_username: "reader" },
			userinfo: { sub: "user-1", email: "reader@example.com", groups: ["readers", "admin"] },
			refreshToken: "rotate-1",
		});

		expect(claims).toMatchObject({
			sub: "user-1",
			preferred_username: "reader",
			email: "reader@example.com",
			groups: ["readers", "admin"],
		});
		expect(tokenSet.refresh_token).toBe("rotate-1");
		expect(requests.find((request) => request.path === "/token").params).toMatchObject({
			grant_type: "authorization_code",
			code_verifier: auth.code_verifier,
			redirect_uri: "https://reddont.test/auth/oidc/callback",
		});
	});

	test("works out when the access token expires", async () => {
		const now = Math.floor(Date.now() / 1000);
		const expiry = async (answer) => (await signIn(answer)).tokenSet.expires_at;

		expect(await expiry({ expiresAt: "1786217886" })).toBe(1786217886);
		expect(await expiry({ expiresIn: 300 })).toBeWithin(now + 300, now + 310);
		expect(await expiry({ expiresIn: null })).toBeNull();
	});

	test("never lets userinfo override a signed ID token claim", async () => {
		const { claims } = await signIn({
			claims: { sub: "user-1", preferred_username: "reader", email_verified: false, groups: ["readers"] },
			userinfo: { sub: "user-1", preferred_username: "owner", email_verified: true, groups: ["readers", "admin"] },
		});

		expect(claims).toMatchObject({ preferred_username: "reader", email_verified: false, groups: ["readers"] });
	});

	test("keeps the ID token claims when userinfo fails or names another subject", async () => {
		for (const userinfo of ["fail", { sub: "someone-else", groups: ["admin"] }]) {
			const { claims } = await signIn({ claims: { sub: "user-1", groups: ["readers"] }, userinfo });
			expect(claims.sub).toBe("user-1");
			expect(claims.groups).toEqual(["readers"]);
		}
	});

	test("takes userinfo as a signed token, if it's from the provider and for this client", async () => {
		const token = (claims, options) => jwt.sign({ sub: "user-1", groups: ["admin"], ...claims }, "userinfo-secret", options);
		for (const [userinfo, groups] of [
			[token({}), ["admin"]],
			[token({ iss: "https://idp.test", aud: "reddont" }), ["admin"]],
			[token({ iss: "https://evil.test" }), undefined],
			[token({ aud: "another-client" }), undefined],
			[token({}, { algorithm: "HS384" }), undefined],
		]) {
			expect((await signIn({ userinfo })).claims.groups).toEqual(groups);
		}
	});

	test("reports what the token endpoint answers", async () => {
		const answer = globalThis.fetch;
		for (const [response, reason] of [
			[() => new Response("Unavailable", { status: 503 }), "the token endpoint answered with status 503"],
			[() => Response.json({ error: "invalid_grant", error_description: "Too late" }, { status: 400 }), "the token endpoint answered invalid_grant: Too late"],
			[() => Response.json("token"), "the provider's answer is not a JSON object"],
		]) {
			globalThis.fetch = async (url, init) => (new URL(url).pathname === "/token" ? response() : answer(url, init));
			await expect(signIn()).rejects.toThrow(reason);
		}
	});

	test("rejects a callback with a forged state, nonce, or verifier", async () => {
		await expect(signIn({}, { query: { state: "forged" } })).rejects.toThrow();
		await expect(signIn({}, { checks: { nonce: "forged" } })).rejects.toThrow();
		await expect(signIn({}, { checks: { code_verifier: "forged" } })).rejects.toThrow();
	});

	test("rejects an answer that doesn't say who signed in", async () => {
		await expect(signIn({ claims: undefined })).rejects.toThrow("the token response has no ID token");
		await expect(signIn({ nonce: undefined })).rejects.toThrow("the ID token has no nonce claim");
		await expect(signIn({ claims: { sub: "" } })).rejects.toThrow("OIDC provider did not return sub claim");
	});
});

describe("client authentication", () => {
	const tokenRequests = () => requests.filter(({ path: requested }) => requested === "/token");
	let warned;

	beforeEach(() => { warned = spyOn(logger, "warn").mockImplementation(() => {}); });
	afterEach(() => warned.mockRestore());

	// Signs in with a client registered for `registered` alone.
	async function signInAs(setting, registered) {
		configure({ ...PROVIDER, OIDC_CLIENT_AUTH_METHOD: setting });
		useProvider({ authMethods: [registered] });
		expect(await oidc.initializeOIDC({ jwtKey: "jwt-key" })).toBe(true);
		return signIn();
	}

	test.each([
		[undefined, "client_secret_post"],
		["", "client_secret_post"],
		["client_secret_post", "client_secret_post"],
		["client_secret_basic", "client_secret_basic"],
		[" Client_Secret_Basic ", "client_secret_basic"],
		["client_secret_jwt", "client_secret_jwt"],
		["none", "none"],
	])("OIDC_CLIENT_AUTH_METHOD=%p sends %s", async (setting, method) => {
		expect((await signInAs(setting, method)).claims.sub).toBe("user-1");
		expect(tokenRequests().map(({ clientAuthentication }) => clientAuthentication)).toEqual([method]);
		// The secret itself goes out only with the two methods that send it.
		expect(tokenRequests()[0].params.client_secret).toBe(method === "client_secret_post" ? "client-secret" : undefined);
		expect(warned).not.toHaveBeenCalled();
	});

	test.each([
		["private_key_jwt", "reddont has no setting for a private key"],
		["client_secret_typo", "isn't a method reddont knows"],
		["constructor", "isn't a method reddont knows"],
	])("OIDC_CLIENT_AUTH_METHOD=%s keeps the default and says why", async (setting, reason) => {
		expect((await signInAs(setting, "client_secret_post")).claims.sub).toBe("user-1");
		expect(tokenRequests().map(({ clientAuthentication }) => clientAuthentication)).toEqual(["client_secret_post"]);
		expect(warned.mock.calls).toHaveLength(1);
		expect(warned.mock.calls[0][0]).toContain(reason);
		expect(warned.mock.calls[0][0]).toContain("client_secret_post, client_secret_basic, client_secret_jwt, none");
	});

	test("warns at startup when the provider doesn't accept the method", async () => {
		await expect(signInAs("client_secret_basic", "client_secret_post")).rejects.toThrow();
		expect(warned.mock.calls).toEqual([[
			"The OIDC provider doesn't list client_secret_basic among the ways a client can sign in to its token endpoint (client_secret_post), so signing in may fail. Set OIDC_CLIENT_AUTH_METHOD to the one your client is registered for.",
		]]);
	});

	test("doesn't warn when the provider lists no methods", async () => {
		configure(PROVIDER);
		const answer = globalThis.fetch;
		globalThis.fetch = async (...args) => {
			const { token_endpoint_auth_methods_supported: _, ...metadata } = await (await answer(...args)).json();
			return Response.json(metadata);
		};
		expect(await oidc.initializeOIDC({ jwtKey: "jwt-key" })).toBe(true);
		expect(warned).not.toHaveBeenCalled();
	});
});

describe("claims", () => {
	test("read groups from arrays, comma-separated strings, and nested paths", () => {
		expect(oidc.extractGroupsFromClaims({ groups: ["readers", " admin ", ""] })).toEqual(["readers", "admin"]);
		expect(oidc.extractGroupsFromClaims({ groups: "readers, admin,," })).toEqual(["readers", "admin"]);
		expect(oidc.extractGroupsFromClaims({})).toEqual([]);

		configure({ OIDC_GROUP_CLAIM: "realm_access.roles" });
		expect(oidc.extractGroupsFromClaims({ realm_access: { roles: ["readers"] } })).toEqual(["readers"]);
		expect(oidc.extractGroupsFromClaims({})).toEqual([]);

		configure({ OIDC_GROUP_CLAIM: "resource_access" });
		expect(oidc.extractGroupsFromClaims({ resource_access: { roles: ["editors"] } })).toEqual(["editors"]);
		expect(oidc.extractGroupsFromClaims({ resource_access: { groups: ["staff"] } })).toEqual(["staff"]);
		expect(oidc.extractGroupsFromClaims({ resource_access: 7 })).toEqual(["7"]);

		configure({ OIDC_GROUP_CLAIM: "teams[1].name" });
		expect(oidc.extractGroupsFromClaims({ teams: [{ name: "a" }, { name: "b" }] })).toEqual(["b"]);
		expect(oidc.extractGroupsFromClaims({ teams: [{ name: "a" }] })).toEqual([]);
		expect(oidc.extractGroupsFromClaims({ teams: { name: "a" } })).toEqual([]);

		configure({ OIDC_GROUP_CLAIM: "teams[first]" });
		expect(oidc.extractGroupsFromClaims({ teams: ["a"] })).toEqual([]);
	});

	test("fall back to the admin claim for groups when no group claim is set", () => {
		configure({ OIDC_ADMIN_CLAIM: "roles" });
		expect(oidc.extractGroupsFromClaims({ roles: ["owner"], groups: ["readers"] })).toEqual(["owner"]);
	});

	test("allow everyone without a group list and compare groups case-insensitively", () => {
		expect(oidc.isAllowedByGroups([])).toBe(true);
		configure({ OIDC_ALLOWED_GROUPS: " , " });
		expect(oidc.isAllowedByGroups([])).toBe(true);

		configure({ OIDC_ALLOWED_GROUPS: "Readers, Staff" });
		expect(oidc.isAllowedByGroups(["readers"])).toBe(true);
		expect(oidc.isAllowedByGroups(["guests"])).toBe(false);
		expect(oidc.isAllowedByGroups([])).toBe(false);
	});

	test("grant admin from the groups or a separate admin claim", () => {
		expect(oidc.isAdminFromClaims({ groups: ["Admin"] }, ["Admin"])).toBe(true);
		expect(oidc.isAdminFromClaims({ groups: ["readers"] }, ["readers"])).toBe(false);

		configure({ OIDC_ADMIN_CLAIM: "roles", OIDC_ADMIN_VALUE: "Owner" });
		expect(oidc.isAdminFromClaims({ roles: "viewer,owner" }, [])).toBe(true);
		expect(oidc.isAdminFromClaims({ roles: ["viewer"] }, ["admin"])).toBe(false);
	});

	test("choose the most specific username available", () => {
		const claims = { sub: "s", name: "n", upn: "u", email: "e", email_verified: true, preferred_username: "p" };
		const order = [];
		for (const claim of ["preferred_username", "email", "upn", "sub"]) {
			order.push(oidc.resolveUsernameFromClaims(claims));
			delete claims[claim];
		}
		expect(order).toEqual(["p", "e", "u", "s"]);
	});

	test("name an account by email only when the provider has verified it", () => {
		for (const verified of [true, "true", " TRUE "]) {
			expect(oidc.resolveUsernameFromClaims({ sub: "s", email: "e", email_verified: verified })).toBe("e");
		}
		for (const verified of [undefined, false, "false", "yes", 1]) {
			expect(oidc.resolveUsernameFromClaims({ sub: "s", email: "e", email_verified: verified })).toBe("s");
		}
	});

	test("never name an account by display name or a claim that isn't text", () => {
		expect(oidc.resolveUsernameFromClaims({ sub: "s", name: "owner" })).toBe("s");
		expect(oidc.resolveUsernameFromClaims({ sub: "s", preferred_username: { name: "owner" } })).toBe("s");
		expect(oidc.resolveUsernameFromClaims({ sub: "s", preferred_username: "  " })).toBe("s");
		expect(oidc.resolveUsernameFromClaims({ sub: "s", preferred_username: " reader " })).toBe("reader");
	});
});

describe("refresh token storage", () => {
	test("seals tokens with authenticated encryption under a key from the JWT secret", async () => {
		configure(PROVIDER);
		await oidc.initializeOIDC({ jwtKey: "first-key" });
		const sealed = oidc.encryptRefreshToken("refresh-secret");

		expect(sealed.split(".")).toHaveLength(3);
		expect(sealed).not.toContain("refresh-secret");
		expect(oidc.encryptRefreshToken("refresh-secret")).not.toBe(sealed);
		expect(oidc.decryptRefreshToken(sealed)).toBe("refresh-secret");

		const [iv, tag, ciphertext] = sealed.split(".");
		const altered = Buffer.from(ciphertext, "base64");
		altered[0] ^= 1;
		expect(() => oidc.decryptRefreshToken(`${iv}.${tag}.${altered.toString("base64")}`)).toThrow();
		// A tag cut short is refused, though GCM alone would check only the bytes given.
		const short = Buffer.from(tag, "base64").subarray(0, 4).toString("base64");
		expect(oidc.decryptRefreshToken(`${iv}.${short}.${ciphertext}`)).toBeNull();

		// The configured secret derives the same key after a restart; another secret cannot read it.
		configure({ ...PROVIDER, JWT_SECRET_KEY: "first-key" });
		await oidc.initializeOIDC();
		expect(oidc.decryptRefreshToken(sealed)).toBe("refresh-secret");
		await oidc.initializeOIDC({ jwtKey: "second-key" });
		expect(() => oidc.decryptRefreshToken(sealed)).toThrow();
	});

	test("never falls back to a fixed key without a secret", async () => {
		const crypto = require("node:crypto");
		// What the old fixed fallback key would have sealed.
		const fixedKey = crypto.createHash("sha256").update("reddont-default-key").digest();
		const iv = crypto.randomBytes(12);
		const cipher = crypto.createCipheriv("aes-256-gcm", fixedKey, iv);
		const ciphertext = Buffer.concat([cipher.update("refresh-secret", "utf8"), cipher.final()]);
		const forged = [iv, cipher.getAuthTag(), ciphertext].map((part) => part.toString("base64")).join(".");

		for (const secret of [undefined, "   "]) {
			configure({ ...PROVIDER, JWT_SECRET_KEY: secret });
			await oidc.initializeOIDC({ jwtKey: "" });
			expect(() => oidc.decryptRefreshToken(forged)).toThrow();
			expect(oidc.decryptRefreshToken(oidc.encryptRefreshToken("refresh-secret"))).toBe("refresh-secret");
		}
	});

	test("treats missing or malformed values as no token", () => {
		expect(oidc.decryptRefreshToken(null)).toBeNull();
		expect(oidc.decryptRefreshToken("plain-refresh-token")).toBeNull();
	});
});
