const compression = require("compression");
const express = require("express");
const rateLimit = require("express-rate-limit");
const path = require("node:path");
const crypto = require("node:crypto");
const https = require("https");
const fs = require("fs");
const logger = require("./logger");
const oidc = require("./oidc");
const { Geddit } = require("./geddit.js");
const { PRIVATE_NETWORKS, trustProxySetting } = require("./proxyTrust");
const { resolveJwtKey } = require("./jwtKey");
const {
	AUTH_COOKIE,
	CSRF_COOKIE,
	OIDC_NONCE_COOKIE,
	OIDC_REDIRECT_COOKIE,
	OIDC_STATE_COOKIE,
	OIDC_VERIFIER_COOKIE,
	SECURE_COOKIES,
} = require("./cookieNames");
const { getInstanceRedditAppId, isInstanceRedditOAuthOn } = require("./redditOAuth");
const {
	MEDIA_PROXY_PREFIX,
	createMediaProxy,
	mediaProxyConfig,
	proxiedMediaUrl,
	scheduleMediaCacheSweeps,
} = require("./mediaProxy");
const { createAssets } = require("./utils/assets");
const { localizeRedditLinks } = require("./utils/redditLinks");
const { warmTemplates } = require("./utils/templates");

// CSRF protection is reddont's own double-submit token check, below (the
// csrf_token cookie against the form's _csrf field or X-CSRF-Token).
// nosemgrep: javascript.express.security.audit.express-check-csurf-middleware-usage.express-check-csurf-middleware-usage
const app = express();
// Before anything listens or opens the database: a JWT_SECRET_KEY too short
// to keep stops startup here, with the reason in the log.
let jwtKey;
try {
	jwtKey = resolveJwtKey();
} catch (err) {
	logger.error(err.message);
	process.exit(1);
}
const { key: JWT_KEY, generated: jwtKeyGenerated } = jwtKey;
const httpBinding = process.env.HTTP_BINDING || "0.0.0.0";
const PUBLIC_DIR = path.join(__dirname, "public");
const VIEWS_DIR = path.join(__dirname, "views");
const DASH_DIR = path.join(__dirname, "..", "node_modules", "dashjs", "dist", "modern", "umd");
// Templates open links to Reddit in comments and posts here; see postUtils.pug.
app.locals.localizeRedditLinks = localizeRedditLinks;

function generateCsrfToken() {
	return crypto.randomBytes(32).toString("hex");
}

function safeTokenCompare(a, b) {
	if (typeof a !== "string" || typeof b !== "string") return false;
	const aBuf = Buffer.from(a);
	const bBuf = Buffer.from(b);
	if (aBuf.length !== bBuf.length) return false;
	return crypto.timingSafeEqual(aBuf, bBuf);
}

function isSafeCookieName(name) {
	if (!/^[A-Za-z0-9._-]+$/.test(name)) return false;
	return !["__proto__", "prototype", "constructor"].includes(name);
}

// Only reddont's own cookies, by their current names (see cookieNames.js).
// Over HTTPS that's the __Host- names: a bare "auth_token" could have been set
// by another subdomain, so it's ignored.
function setKnownCookie(cookies, name, value) {
	switch (name) {
		case AUTH_COOKIE:
			cookies[AUTH_COOKIE] = value;
			break;
		case OIDC_STATE_COOKIE:
			cookies[OIDC_STATE_COOKIE] = value;
			break;
		case OIDC_NONCE_COOKIE:
			cookies[OIDC_NONCE_COOKIE] = value;
			break;
		case OIDC_VERIFIER_COOKIE:
			cookies[OIDC_VERIFIER_COOKIE] = value;
			break;
		case OIDC_REDIRECT_COOKIE:
			cookies[OIDC_REDIRECT_COOKIE] = value;
			break;
		case CSRF_COOKIE:
			cookies[CSRF_COOKIE] = value;
			break;
		default:
			break;
	}
}

function parseCookies(cookieHeader) {
	const cookies = {
		[AUTH_COOKIE]: undefined,
		[OIDC_STATE_COOKIE]: undefined,
		[OIDC_NONCE_COOKIE]: undefined,
		[OIDC_VERIFIER_COOKIE]: undefined,
		[OIDC_REDIRECT_COOKIE]: undefined,
		[CSRF_COOKIE]: undefined,
	};
	if (typeof cookieHeader !== "string" || cookieHeader.length === 0) {
		return cookies;
	}

	for (const rawCookie of cookieHeader.split(";")) {
		const [rawName, ...rawValueParts] = rawCookie.split("=");
		const name = rawName ? rawName.trim() : "";
		if (!name) continue;
		if (!isSafeCookieName(name)) continue;
		const rawValue = rawValueParts.join("=").trim();
		try {
			setKnownCookie(cookies, name, decodeURIComponent(rawValue));
		} catch {
			setKnownCookie(cookies, name, rawValue);
		}
	}

	return cookies;
}

module.exports = { JWT_KEY };

// teddit's USE_REDDIT_OAUTH. Like teddit, ask for the app's token at
// startup, so a wrong REDDIT_APP_ID shows in the log right away.
function startInstanceRedditOAuth() {
	const appId = getInstanceRedditAppId();
	if (appId) {
		logger.info("Reddit OAuth app from REDDIT_APP_ID is on for every user");
		new Geddit().authorize({ oauthAppId: appId }).then((fetchOptions) => {
			if (fetchOptions) logger.info("Reddit granted the instance's OAuth app a token");
		});
	} else if (isInstanceRedditOAuthOn()) {
		logger.warn("USE_REDDIT_OAUTH is on, but REDDIT_APP_ID isn't an installed app's ID; the instance's OAuth app is off");
	}
}

// Reddit's images and video through reddont when MEDIA_PROXY is set (#92).
// It needs the parsed cookies to check the session, and it goes ahead of the
// CSRF cookie, so a cached file carries no Set-Cookie, and ahead of the
// browser rate limit, which one page of thumbnails would use up.
function mountMediaProxy() {
	const { authenticateToken } = require("./auth");
	const { dataDir } = require("./db");
	const config = mediaProxyConfig(process.env, dataDir);
	for (const warning of config.warnings) logger.warn(warning);
	const mediaProxy = createMediaProxy(config);
	if (!mediaProxy) return;
	if (config.mode === "disk") {
		fs.mkdirSync(config.cacheDir, { recursive: true });
		scheduleMediaCacheSweeps(config.cacheDir, config.cacheHours);
		const kept = config.cacheHours > 0 ? `for ${config.cacheHours} hours` : "until deleted";
		logger.info(`Media proxy: disk, keeping Reddit's media in ${config.cacheDir} ${kept}`);
	} else {
		logger.info("Media proxy: stream, passing Reddit's media through");
	}
	app.use(MEDIA_PROXY_PREFIX, authenticateToken, mediaProxy);
	app.locals.mediaProxyUrl = proxiedMediaUrl;
}

async function bootstrap() {
	if (jwtKeyGenerated) {
		logger.warn(
			"JWT_SECRET_KEY is unset: sessions are signed with a random key made at startup, so they end when reddont restarts, and so do stored OIDC refresh tokens. Set JWT_SECRET_KEY to a long random value, such as the output of `openssl rand -hex 32`.",
		);
	}
	startInstanceRedditOAuth();
	// Initialize OIDC early so route priority behaves deterministically
	try {
		const initialized = await oidc.initializeOIDC({ jwtKey: JWT_KEY });
		if (initialized) {
			logger.info("OIDC enabled");
		} else {
			logger.info("OIDC not enabled");
		}
	} catch (err) {
		// Graceful degradation: do not prevent server start
		logger.error("OIDC initialization failed; continuing without OIDC.", err);
	}

	app.set("views", VIEWS_DIR);
	app.set("view engine", "pug");
	// Express keeps compiled templates only when NODE_ENV is production.
	// Without that every page compiled its templates again, which took 100 times
	// as long as filling them in and held up every other request meanwhile.
	// NODE_ENV=development compiles each time, to show edits to templates.
	const keepTemplates = process.env.NODE_ENV !== "development";
	app.set("view cache", keepTemplates);

	// Browser security headers on every response, static files included. Other
	// sites may not frame reddont, which holds Reddit credentials and one-click
	// settings; links leave without the page's address; and a browser reads each
	// file only as the type sent. ZAP's baseline scan checks these (dev/zap/).
	app.disable("x-powered-by");
	app.use((_req, res, next) => {
		res.set({
			"X-Content-Type-Options": "nosniff",
			"X-Frame-Options": "DENY",
			"Referrer-Policy": "same-origin",
		});
		next();
	});

	// Pages, styles, scripts and the API's JSON and feeds go out compressed, at
	// about a tenth of their size. The media proxy passes Reddit's bytes on as
	// they are. A page's CSRF token can't be guessed from compressed sizes
	// (BREACH): a request another site starts comes without the SameSite=Strict
	// CSRF cookie, so each one's page holds a new token.
	app.use(
		compression({
			filter: (req, res) =>
				!req.originalUrl.startsWith(`${MEDIA_PROXY_PREFIX}/`) && compression.filter(req, res),
		}),
	);

	// CRITICAL: Set trust proxy BEFORE any cookie/session middleware.
	// Forwarded headers count only from a trusted proxy (see proxyTrust.js).
	const trustProxy = trustProxySetting(process.env, { oidcEnabled: oidc.isOIDCEnabled() });
	if (trustProxy === PRIVATE_NETWORKS) {
		logger.warn(
			"REVERSE_PROXY_WHITELIST is empty: forwarded headers count only from loopback and private-network addresses. Set it to your proxy's address.",
		);
	}
	if (trustProxy) {
		try {
			app.set("trust proxy", trustProxy);
			logger.info(`Trust proxy enabled for: ${trustProxy.join(", ")}`);
		} catch (err) {
			logger.error(
				`REVERSE_PROXY_WHITELIST should list IP addresses or CIDR ranges; forwarded headers count from no one. ${err.message}`,
			);
		}
	}

	const routes = require("./routes/index");
	const apiRoutes = require("./routes/api");
	const { describeApiWhitelist } = require("./apiAuth");
	app.use(express.json());
	// "load more comments" posts every hidden reply ID back to the server. A
	// group of about 6,000 of Reddit's 13-character IDs passes the default
	// 100 KB limit, so this route accepts more (about 130,000 IDs).
	app.use("/comments/:id/more", express.urlencoded({ extended: true, limit: "2mb" }));
	// Form encoding can use nine bytes per character in a 40,000-character text post.
	app.use("/reddit/submit", express.urlencoded({ extended: false, limit: "384kb" }));
	app.use(express.urlencoded({ extended: true }));
	const assets = createAssets([
		["/vendor/", DASH_DIR],
		["/", PUBLIC_DIR],
	]);
	app.locals.assetUrl = assets.assetUrl;
	app.use(express.static(PUBLIC_DIR, { setHeaders: assets.setHeaders }));
	app.use(express.static(path.join(__dirname, "assets")));
	// Serve dash.js from our own origin; privacy browsers (Brave, Vanadium)
	// block third-party CDN scripts, which broke hosted-video playback (#24).
	app.use("/vendor", express.static(DASH_DIR, { setHeaders: assets.setHeaders }));
	// The key-authenticated API is mounted ahead of the cookie, CSRF, and
	// browser rate-limit middlewares: it is stateless, uses no cookies, and
	// enforces its own source-address whitelist and rate limit.
	app.use("/api/v1", apiRoutes);
	const apiWhitelist = describeApiWhitelist();
	logger.info(
		`API (/api/v1) source whitelist: ${apiWhitelist.description}${apiWhitelist.configured ? "" : " (default)"}`,
	);

	app.use((req, _res, next) => {
		req.cookies = parseCookies(req.headers.cookie);
		next();
	});

	mountMediaProxy();

	app.use((req, res, next) => {
		let csrfToken = req.cookies?.[CSRF_COOKIE];
		if (typeof csrfToken !== "string" || csrfToken.length < 32) {
			csrfToken = generateCsrfToken();
			res.cookie(CSRF_COOKIE, csrfToken, {
				httpOnly: true,
				secure: SECURE_COOKIES,
				// Strict, unlike the Lax session cookie: a browser never sends
				// it with a request another site starts, so no such request
				// passes the check below.
				sameSite: "Strict",
				path: "/",
			});
		}
		res.locals.csrfToken = csrfToken;
		next();
	});

	app.use((req, res, next) => {
		if (["GET", "HEAD", "OPTIONS"].includes(req.method)) return next();
		const cookieToken = req.cookies?.[CSRF_COOKIE];
		const requestToken = req.get("x-csrf-token") || req.body?._csrf;

		if (!safeTokenCompare(cookieToken, requestToken)) {
			logger.warn("Rejected request due to invalid CSRF token", {
				method: req.method,
				path: req.path,
			});
			return res.status(403).send("Invalid CSRF token");
		}

		return next();
	});

	app.use(
		rateLimit({
			windowMs: 15 * 60 * 1000,
			max: process.env.RATE_LIMIT || 100,
			message: "Too many requests from this IP, please try again later.",
			standardHeaders: true,
			legacyHeaders: false,
			// Skip X-Forwarded-For validation when not behind a reverse proxy
			validate: { xForwardedForHeader: false },
		}),
	);

	app.use("/", routes);

	// The first reader shouldn't wait for templates to compile either.
	const warm = () => {
		if (keepTemplates) warmTemplates(VIEWS_DIR);
	};

	const sslCertPath = process.env.REDDONT_SSL_CERT_PATH;
	const sslKeyPath = process.env.REDDONT_SSL_KEY_PATH;

	if (sslCertPath && sslKeyPath) {
		try {
			const sslCert = fs.readFileSync(sslCertPath, "utf8");
			const sslKey = fs.readFileSync(sslKeyPath, "utf8");

			const httpsServer = https.createServer(
				{
					key: sslKey,
					cert: sslCert,
				},
				app,
			);

			const port = process.env.REDDONT_PORT || 3000;
			httpsServer.listen(port, httpBinding, () => {
				logger.info(`HTTPS server started on port ${port}`);
				warm();
			});
		} catch (err) {
			logger.error("Failed to load SSL certificate or key:", err.message);
			process.exit(1);
		}
	} else {
		logger.warn("SSL_CERT_PATH or SSL_KEY_PATH not provided. Falling back to HTTP.");
		const port = process.env.REDDONT_PORT || 3000;
		const server = app.listen(port, httpBinding, () => {
			logger.info(`HTTP server started on port ${server.address().port}`);
			warm();
		});
	}
}

bootstrap().catch((err) => {
	logger.error("Server startup failed", err);
	process.exit(1);
});
