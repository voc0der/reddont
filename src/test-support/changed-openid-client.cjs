// Signs in and refreshes once with an openid-client that lacks one function, or
// whose ID token claims can't be read, then prints what happened as JSON. It is
// a process of its own because a replaced package stays replaced.
//   bun changed-openid-client.cjs <function name | unreadable-claims>
const fs = require("node:fs");
const path = require("node:path");
const { ISSUER, authorizationCode, createFakeIdp } = require("./fake-idp.cjs");
const dataDir = process.env.REDDONT_DATA_DIR;
if (!dataDir || !fs.existsSync(path.join(dataDir, ".openid-client-test")) || fs.existsSync(path.join(dataDir, "reddont.db"))) {
	throw new Error("This fixture requires a marked, empty temporary data directory");
}

const change = process.argv[2];
Object.assign(process.env, {
	OIDC_ENABLED: "true",
	OIDC_ISSUER_URL: ISSUER,
	OIDC_CLIENT_ID: "reddont",
	OIDC_CLIENT_SECRET: "client-secret",
	OIDC_REDIRECT_URI: "https://reddont.test/auth/oidc/callback",
});
const requests = [];
globalThis.fetch = createFakeIdp({
	clientId: process.env.OIDC_CLIENT_ID,
	clientSecret: process.env.OIDC_CLIENT_SECRET,
	onRequest: ({ path: requested, params }) => requests.push(params.grant_type || requested),
}).fetch;

async function changedClient() {
	const exports = { ...await import(require.resolve("openid-client")) };
	if (change === "unreadable-claims") {
		exports.authorizationCodeGrant = async () => ({ claims() { throw new Error("unreadable claims"); } });
	} else if (typeof exports[change] === "function") {
		delete exports[change];
	} else {
		throw new Error(`openid-client has no function ${change}`);
	}
	Bun.plugin({
		name: "changed-openid-client",
		setup: (build) => build.module("openid-client", () => ({ exports, loader: "object" })),
	});
}

async function signIn(oidc) {
	const auth = await oidc.getAuthorizationUrl();
	const code = authorizationCode({
		nonce: auth.nonce,
		codeChallenge: new URL(auth.authorizationUrl).searchParams.get("code_challenge"),
		claims: { sub: "user-1", email: "one@example.com" },
		userinfo: { sub: "user-1", groups: ["admin"] },
	});
	return (await oidc.handleCallback({ query: { code, state: auth.state } }, auth)).claims;
}

async function refresh(oidc) {
	const { db } = require("../db");
	const { lastInsertRowid } = db
		.query("INSERT INTO users (username, oidc_refresh_token) VALUES ('reader', ?)")
		.run(oidc.encryptRefreshToken("keep-1"));
	return oidc.refreshAccessToken(lastInsertRowid);
}

(async () => {
	await changedClient();
	const oidc = require("../oidc");
	await oidc.initializeOIDC({ jwtKey: "test-key" });
	const outcome = { enabled: oidc.isOIDCEnabled(), initError: oidc.getInitError()?.message };
	await signIn(oidc).then((claims) => { outcome.claims = claims; }, (error) => { outcome.error = error.message; });
	outcome.refreshed = await refresh(oidc);
	console.log(JSON.stringify({ ...outcome, requests }));
})();
