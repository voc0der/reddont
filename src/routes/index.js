const express = require("express");
const he = require("he");
const crypto = require("node:crypto");
const geddit = require("../geddit.js");
const { db } = require("../db");
const {
	authenticateToken,
	authenticateAdmin,
	clearAuthTokenCookie,
	getAuthSession,
	setAuthTokenCookie,
} = require("../auth");
const {
	clearUserApiKey,
	describeApiWhitelist,
	setUserApiKey,
} = require("../apiAuth");
const { validateInviteToken } = require("../invite");
const logger = require("../logger");
const oidc = require("../oidc");
const { unescapeSelfText } = require("../utils/redditHtml");
const { localRedditPath } = require("../utils/redditLinks");
const { browserListing, isRecentFeed, parseFeedQuery } = require("../utils/redditListing");
const {
	parseSearchQuery,
	searchHref,
	searchRequestOptions,
} = require("../utils/redditSearch");
const {
	MORE_COMMENTS_LIMIT,
	commentSort,
	expandMoreComments,
} = require("../utils/redditComments");
const {
	describeRedditAuthPlan,
	instanceReadOnly,
	getRedditAuthHeaders,
	getRedditAuthStatus,
	getRedditOAuthStatus,
	getRedditRequestOptions,
	hasRedditAuth,
	normalizeRedditAuthInput,
	normalizeRedditAuthPrimary,
	serializeRedditAuthHeaders,
} = require("../redditAuth");
const { getRedditAccount } = require("../redditAccount");
const { MAX_TEXT_LENGTH: CLEANUP_TEXT_LENGTH, cleanupStatus } = require("../redditCleanup");
const { normalizeRedditAppId } = require("../redditOAuth");

const router = express.Router();
const G = new geddit.Geddit();
const { SAFE_REDIRECT_FALLBACK, getSafeRedirectTarget } = require("../utils/safeRedirect");
const { dashboardMessage, loginMessage } = require("../utils/pageMessages");
const {
	clearLoginFailures,
	isLoginBlocked,
	recordLoginFailure,
} = require("../loginLimits");
const {
	OIDC_COOKIE_PATH,
	OIDC_NONCE_COOKIE,
	OIDC_REDIRECT_COOKIE,
	OIDC_STATE_COOKIE,
	OIDC_VERIFIER_COOKIE,
} = require("../cookieNames");

// The OIDC sign-in in flight. Always Secure, as before; SameSite=Lax so the
// provider's redirect back to the callback carries them.
const OIDC_COOKIE_OPTIONS = {
	httpOnly: true,
	secure: true,
	sameSite: "Lax",
	path: OIDC_COOKIE_PATH,
};

function firstValue(value) {
	if (Array.isArray(value)) return value[0];
	return value;
}

function normalizeIp(ip) {
	if (!ip || typeof ip !== "string") return "";
	if (ip.startsWith("::ffff:")) return ip.slice(7);
	return ip;
}

function isLoopbackIp(ip) {
	return ip === "127.0.0.1" || ip === "::1";
}

function getTrustedProxyIps() {
	return (process.env.REVERSE_PROXY_WHITELIST || "")
		.split(",")
		.map((ip) => normalizeIp(ip.trim()))
		.filter(Boolean);
}

function isRemoteHeaderLoginEnabled() {
	const value = String(process.env.REMOTE_HEADER_LOGIN || "").toLowerCase();
	return value === "true" || value === "1";
}

function getRemoteHeaderUser(req) {
	const raw = firstValue(
		req.headers["remote-user"] || req.headers.http_auth_user,
	);
	return typeof raw === "string" ? raw.trim() : "";
}

function getRemoteHeaderGroups(req) {
	const raw = firstValue(
		req.headers["remote-groups"] || req.headers.http_remote_groups,
	);
	if (typeof raw !== "string" || !raw.trim()) return [];
	return raw
		.split(",")
		.map((group) => group.trim())
		.filter(Boolean);
}

function isTrustedRemoteHeaderSource(req) {
	const remoteAddress = normalizeIp(req.socket?.remoteAddress || "");
	if (!remoteAddress) return false;
	if (isLoopbackIp(remoteAddress)) return true;
	const trustedProxyIps = getTrustedProxyIps();
	return trustedProxyIps.includes(remoteAddress);
}

function getRequestedRedirect(req, fallback = SAFE_REDIRECT_FALLBACK) {
	return getSafeRedirectTarget(
		firstValue(req.query?.redirect) || firstValue(req.query?.direct),
		fallback,
	);
}

function canUseRemoteHeaderLogin(req) {
	return (
		isRemoteHeaderLoginEnabled() &&
		Boolean(getRemoteHeaderUser(req)) &&
		isTrustedRemoteHeaderSource(req)
	);
}

function sanitizeSubredditPath(value) {
	const raw = firstValue(value);
	if (typeof raw !== "string") return "";
	const cleaned = raw
		.split("+")
		.map((part) => part.trim().replace(/^r\//i, ""))
		.filter((part) => /^[A-Za-z0-9_]{1,21}$/.test(part));
	return cleaned.join("+");
}

function sanitizeSingleSubreddit(value) {
	const subreddit = sanitizeSubredditPath(value);
	if (!subreddit || subreddit.includes("+")) return "";
	return subreddit;
}

function sanitizeThingId(value) {
	const raw = firstValue(value);
	if (typeof raw !== "string") return "";
	const trimmed = raw.trim();
	return /^[A-Za-z0-9_]+$/.test(trimmed) ? trimmed : "";
}

// What can be saved, by fullname: t3_ and a post's base36 id, or t1_ and a
// comment's. Reddit's ids are lowercase, so a saved name matches what Reddit
// sends back.
function sanitizeSavedName(value) {
	const raw = firstValue(value);
	if (typeof raw !== "string") return "";
	const name = raw.trim().toLowerCase();
	return /^t[13]_[a-z0-9]{1,20}$/.test(name) ? name : "";
}

// SQLite's CURRENT_TIMESTAMP is UTC written without a zone
// ("2026-11-15 20:26:50"), which Date.parse would take as local time.
function sqliteTimestampMs(value) {
	return value ? Date.parse(`${String(value).replace(" ", "T")}Z`) : Number.NaN;
}

function savingEnabled(user) {
	return user?.enableSaving === 1;
}

function generateRandomPassword(length = 12) {
	const bytes = crypto.randomBytes(length);
	return bytes.toString("base64").slice(0, length); // Convert to base64 and slice to desired length
}

// Middleware to check if user is logged in via HTTP headers
async function loginViaHeaders(req, res, next) {
	const remoteUser = getRemoteHeaderUser(req);
	const remoteGroups = getRemoteHeaderGroups(req);

	if (
		!isRemoteHeaderLoginEnabled() ||
		!remoteUser ||
		!isTrustedRemoteHeaderSource(req)
	) {
		if (isRemoteHeaderLoginEnabled() && remoteUser) {
			logger.warn("Ignoring remote header login from untrusted source");
		} else if (isRemoteHeaderLoginEnabled()) {
			logger.debug("Remote user header missing");
		}
		return res.redirect("/login");
	}

	// If remoteUser is present, set user info and validate
	req.user = {
		username: remoteUser, // Store username in req.user
		isAdmin: remoteGroups.includes(process.env.ADMIN_GROUP || "admin"), // Check if user is an admin
		validated: true, // Flag to mark user as validated via headers
	};

	// Check if the user already exists in the database
	const existingUser = db
		.query("SELECT * FROM users WHERE username = $username")
		.get({ username: remoteUser });

	if (!existingUser) {
		// If user does not exist, automatically register them
		try {
			const randomPassword = generateRandomPassword(52);
			const hashedPassword = await Bun.password.hash(randomPassword); // Hash the random password

			const insertedRecord = db
				.query(
					"INSERT INTO users (username, password_hash, isAdmin, groups) VALUES ($username, $hashedPassword, $isAdmin, $groups)",
				)
				.run({
					username: remoteUser,
					hashedPassword,
					isAdmin: req.user.isAdmin ? 1 : 0,
					groups: JSON.stringify(remoteGroups),
				});

			const userId = insertedRecord.lastInsertRowid;
			setAuthTokenCookie(res, remoteUser, userId);

			const redirectTo = getRequestedRedirect(req);
			return res.redirect(redirectTo);
		} catch (error) {
			logger.error("Error creating user from headers:", error);
			return res.render("login", {
				message: "Error creating account, please try again.",
			});
		}
	} else {
		// Set user id from the database record
		req.user.id = existingUser.id;

		// Keep isAdmin/groups in sync with remote headers
		if (remoteGroups.length > 0) {
			const newGroups = JSON.stringify(remoteGroups);
			const isAdmin = req.user.isAdmin ? 1 : 0;
			if (
				existingUser.isAdmin !== isAdmin ||
				(existingUser.groups || "[]") !== newGroups
			) {
				db.query(
					"UPDATE users SET isAdmin = $isAdmin, groups = $groups WHERE id = $id",
				).run({
					isAdmin,
					groups: newGroups,
					id: req.user.id,
				});
			}
		}

		setAuthTokenCookie(res, remoteUser, existingUser.id);
		const redirectTo = getRequestedRedirect(req);
		return res.redirect(redirectTo);
	}
}

const commonRenderOptions = {
	theme: process.env.REDDONT_THEME,
};

function feedErrorOptions(req, redditRequestOptions, fragment = false) {
	return {
		missingRedditAuth: !hasRedditAuth(redditRequestOptions),
		retryUrl: fragment
			? getSafeRedirectTarget(req.query.currentUrl)
			: getSafeRedirectTarget(req.originalUrl),
		fragment,
		user: req.user,
		query: req.query,
		...commonRenderOptions,
	};
}

function commentErrorOptions(req, redditRequestOptions, redditUrl) {
	return {
		...feedErrorOptions(req, redditRequestOptions),
		errorTitle: "Comments unavailable",
		errorSubject: "these comments",
		redditUrl,
	};
}

function getFeedPosts(subreddit, query, requestOptions, recentOnly) {
	return browserListing(
		(options) => G.getSubmissions(query.sort, subreddit, options, requestOptions),
		query,
		recentOnly,
	);
}

function getSubscribedSubs(userId) {
	return db
		.query("SELECT subreddit FROM subscriptions WHERE user_id = $id")
		.all({ id: userId })
		.map((s) => s.subreddit.toLowerCase());
}

// The desktop header lists the signed-in user's subscriptions on every page.
// Views call this while rendering, after authenticateToken has set req.user.
router.use((req, res, next) => {
	res.locals.navSubscriptions = () =>
		req.user
			? db
					.query(
						"SELECT subreddit FROM subscriptions WHERE user_id = $id ORDER BY LOWER(subreddit)",
					)
					.all({ id: req.user.id })
					.map((s) => s.subreddit)
			: [];
	// Saved posts and comments show "unsave". The names load the first time
	// a page asks, and only for users who turned saving on.
	let savedNames;
	res.locals.isSaved = (name) => {
		if (!savingEnabled(req.user)) return false;
		savedNames ??= new Set(
			db
				.query("SELECT fullname FROM saved_things WHERE user_id = $id")
				.all({ id: req.user.id })
				.map((row) => row.fullname),
		);
		return savedNames.has(String(name).toLowerCase());
	};
	next();
});

// about.json escapes the subreddit's sidebar HTML the way listings escape
// self-text; the desktop sidebar renders it.
function decodeSidebar(about) {
	if (about?.description_html) {
		about.description_html = he.decode(about.description_html);
	}
	return about;
}

router.use("/reddit", authenticateToken, require("./redditWrites"));

// GET /
router.get("/", authenticateToken, async (req, res) => {
	const subs = db
		.query("SELECT * FROM subscriptions WHERE user_id = $id")
		.all({ id: req.user.id });

	// Home is a broad feed like all and popular, so it keeps their age cap.
	const recentOnly = true;
	const query = parseFeedQuery(req.query, recentOnly);

	// If no subscriptions, redirect to /r/all
	if (subs.length === 0) {
		const qs = `?${new URLSearchParams(query).toString()}`;
		return res.redirect(`/r/all${qs}`);
	}

	// Build multi-reddit internally (don't put in URL)
	const subreddit = subs.map((s) => s.subreddit).join("+");
	const isMulti = true;
	const isHomePage = true; // Flag to indicate this is the home page

	const redditRequestOptions = getRedditRequestOptions(req.user);
	const postsReq = getFeedPosts(
		subreddit,
		query,
		redditRequestOptions,
		recentOnly,
	);
	const aboutReq = G.getSubreddit(subreddit, redditRequestOptions);
	const [posts, about] = await Promise.all([postsReq, aboutReq]);
	if (!Array.isArray(posts?.posts)) {
		return res
			.status(502)
			.render("feed-error", feedErrorOptions(req, redditRequestOptions));
	}

	if (posts?.posts) {
		posts.posts.forEach(unescapeSelfText);
	}

	res.render("index", {
		subreddit,
		recentOnly,
		posts,
		about: decodeSidebar(about),
		query,
		isMulti,
		isHomePage,
		user: req.user,
		isSubbed: false,
		subscribedSubs: subs.map((s) => s.subreddit.toLowerCase()),
		currentUrl: req.url,
		...commonRenderOptions,
	});
});

// GET /r/:id
router.get("/r/:subreddit", authenticateToken, async (req, res) => {
	const subreddit = sanitizeSubredditPath(req.params.subreddit);
	if (!subreddit) {
		return res.status(400).send("Invalid subreddit");
	}
	const isMulti = subreddit.includes("+");
	const recentOnly = isRecentFeed(subreddit);
	const query = parseFeedQuery(req.query, recentOnly);

	let isSubbed = false;
	if (!isMulti) {
		isSubbed =
			db
				.query(
					"SELECT * FROM subscriptions WHERE user_id = $id AND subreddit = $subreddit",
				)
				.get({ id: req.user.id, subreddit }) !== null;
	}

	const redditRequestOptions = getRedditRequestOptions(req.user);
	const postsReq = getFeedPosts(
		subreddit,
		query,
		redditRequestOptions,
		recentOnly,
	);
	const aboutReq = G.getSubreddit(subreddit, redditRequestOptions);
	const [posts, about] = await Promise.all([postsReq, aboutReq]);
	if (!Array.isArray(posts?.posts)) {
		return res
			.status(502)
			.render("feed-error", feedErrorOptions(req, redditRequestOptions));
	}

	if (posts?.posts) {
		posts.posts.forEach(unescapeSelfText);
	}

	res.render("index", {
		subreddit,
		recentOnly,
		posts,
		about: decodeSidebar(about),
		query,
		isMulti,
		user: req.user,
		isSubbed,
		subscribedSubs: getSubscribedSubs(req.user.id),
		currentUrl: req.url,
		...commonRenderOptions,
	});
});

// GET /r/:subreddit/s/:shareId
// A Reddit share link, as comments and posts link them (utils/redditLinks.js),
// opens its post here once Reddit says which post it is, or on Reddit if not.
router.get("/r/:subreddit/s/:shareId", authenticateToken, async (req, res) => {
	const subreddit = sanitizeSingleSubreddit(req.params.subreddit);
	const shareId = req.params.shareId;
	if (!subreddit || !/^[A-Za-z0-9]{1,32}$/.test(shareId)) {
		return res.status(400).send("Invalid share link");
	}
	const permalink = await G.resolveShareLink(subreddit, shareId);
	const target = permalink ? localRedditPath(permalink) : null;
	if (target?.startsWith("/comments/")) return res.redirect(target);
	res.redirect(`https://www.reddit.com/r/${subreddit}/s/${shareId}`);
});

// API endpoint to fetch more posts for infinite scroll
router.get("/api/r/:subreddit/posts", authenticateToken, async (req, res) => {
	let subreddit = req.params.subreddit;

	// Handle "home" as a special case - build multi-reddit from subscriptions
	if (subreddit === "home") {
		const subs = db
			.query("SELECT * FROM subscriptions WHERE user_id = $id")
			.all({ id: req.user.id });
		const sanitizedSubs = subs
			.map((s) => sanitizeSingleSubreddit(s.subreddit))
			.filter(Boolean);
		subreddit = sanitizedSubs.join("+") || "all";
	} else {
		subreddit = sanitizeSubredditPath(subreddit);
		if (!subreddit) {
			return res.status(400).json({ error: "Invalid subreddit" });
		}
	}

	const recentOnly = req.params.subreddit === "home" || isRecentFeed(subreddit);
	const query = parseFeedQuery(req.query, recentOnly);
	const redditRequestOptions = getRedditRequestOptions(req.user);
	const posts = await getFeedPosts(
		subreddit,
		query,
		redditRequestOptions,
		recentOnly,
	);
	if (!Array.isArray(posts?.posts)) {
		return res.render(
			"feed-error",
			feedErrorOptions(req, redditRequestOptions, true),
			(err, html) => {
				if (err) {
					logger.error("Failed to render feed error", err);
					return res.status(500).json({ error: "render_error" });
				}
				return res.status(502).json({ error: "upstream_error", html, after: null });
			},
		);
	}

	if (posts?.posts) {
		posts.posts.forEach(unescapeSelfText);
	}

	// Render posts as HTML partial
	const html = await new Promise((resolve, reject) => {
		res.render(
			"posts-partial",
			{
				posts: posts ? posts.posts : [],
				recentOnly,
				after: posts.after,
				query,
				subreddit: req.params.subreddit === "home" ? "home" : subreddit,
				subscribedSubs: getSubscribedSubs(req.user.id),
				currentUrl: req.query.currentUrl || req.originalUrl,
				user: req.user,
				...commonRenderOptions,
			},
			(err, html) => {
				if (err) reject(err);
				else resolve(html);
			},
		);
	});

	// Return JSON with HTML and after cursor
	res.json({
		html,
		after: posts ? posts.after : null,
		empty: posts.posts.length === 0,
		expiresAt: posts.expiresAt,
	});
});

// GET /comments/:id
router.get("/comments/:id", authenticateToken, async (req, res) => {
	const id = sanitizeThingId(req.params.id);
	if (!id) {
		return res.status(400).send("Invalid submission id");
	}

	const params = {
		limit: 50,
		sr_detail: true,
		sort: commentSort(req.query.sort),
	};
	const redditRequestOptions = getRedditRequestOptions(req.user);
	const [response, redditAccount] = await Promise.all([
		G.getSubmissionComments(id, params, redditRequestOptions),
		getRedditAccount(req.redditWriteCredential),
	]);
	if (!response) {
		return res
			.status(502)
			.render("feed-error", commentErrorOptions(req, redditRequestOptions, `https://www.reddit.com/comments/${id}/`));
	}
	const data = unescape_submission(response);
	const isSubbed = getSubscribedSubs(req.user.id).includes(
		String(data.post.subreddit).toLowerCase(),
	);
	res.render("comments", {
		data,
		isSubbed,
		redditAccount,
		user: req.user,
		from: req.query.from,
		query: req.query,
		commentSort: params.sort,
		...commonRenderOptions,
	});
});

// POST keeps large hidden-comment queues out of URLs and proxy header limits.
router.post("/comments/:id/more", authenticateToken, async (req, res) => {
	const id = req.params.id;
	const { children: rawChildren, parent_id: parentId } = req.body || {};
	if (
		!/^[a-z0-9]+$/i.test(id) || typeof rawChildren !== "string" ||
		!/^[a-z0-9]+(?:,[a-z0-9]+)*$/i.test(rawChildren) ||
		typeof parentId !== "string" || !/^t[13]_[a-z0-9]+$/i.test(parentId) ||
		(parentId.startsWith("t3_") && parentId !== `t3_${id}`)
	) {
		return res.status(400).send("Invalid comment identifiers");
	}
	const children = [...new Set(rawChildren.split(","))];
	const sort = commentSort(req.body.sort);
	const [things, redditAccount] = await Promise.all([
		G.getMoreComments(id, children.slice(0, MORE_COMMENTS_LIMIT), sort, getRedditRequestOptions(req.user)),
		getRedditAccount(req.redditWriteCredential),
	]);
	if (!things) return res.status(502).send("Unable to load comments. Please try again.");
	const comments = expandMoreComments(things, {
		children,
		parentId,
		count: Math.max(children.length, Math.min(Number.MAX_SAFE_INTEGER, Number(req.body.count) || 0)),
	});
	comments.forEach(unescape_comment);
	const inline = req.get("accept") === "application/json";
	const options = {
		comments,
		parent_id: id,
		commentSort: sort,
		redditAccount,
		depth: inline ? Math.max(0, Math.min(1000, Math.floor(Number(req.body.depth)) || 0)) : 0,
		user: req.user,
		...commonRenderOptions,
	};
	res.set("Cache-Control", "no-store");
	if (!inline) return res.render("single_comment_thread", options);
	res.render("comments_fragment", options, (err, html) => {
		if (err) return res.status(500).json({ error: "Unable to render comments" });
		res.json({ html });
	});
});

// GET /comments/:parent_id/comment/:child_id
router.get(
	"/comments/:parent_id/comment/:child_id",
	authenticateToken,
	async (req, res) => {
		const parent_id = sanitizeThingId(req.params.parent_id);
		const child_id = sanitizeThingId(req.params.child_id);
		if (!parent_id || !child_id) {
			return res.status(400).send("Invalid comment thread identifiers");
		}

		const params = {
			limit: 50,
			sort: commentSort(req.query.sort),
		};
		const redditRequestOptions = getRedditRequestOptions(req.user);
		const [response, redditAccount] = await Promise.all([
			G.getSingleCommentThread(parent_id, child_id, params, redditRequestOptions),
			getRedditAccount(req.redditWriteCredential),
		]);
		// Reddit answers 404 here for comments with the 13-character IDs it
		// introduced on 2026-10-21, so offer the thread on Reddit itself.
		if (!response) {
			return res
				.status(502)
				.render("feed-error", commentErrorOptions(req, redditRequestOptions, `https://www.reddit.com/comments/${parent_id}/_/${child_id}/`));
		}
		const comments = response.comments;
		comments.forEach(unescape_comment);
		res.render("single_comment_thread", {
			comments,
			parent_id,
			commentSort: params.sort,
			redditAccount,
			user: req.user,
			...commonRenderOptions,
		});
	},
);

// GET /subs
router.get("/subs", authenticateToken, async (req, res) => {
	const subs = db
		.query(
			"SELECT * FROM subscriptions WHERE user_id = $id ORDER by LOWER(subreddit)",
		)
		.all({ id: req.user.id });

	res.render("subs", {
		subs,
		user: req.user,
		query: req.query,
		...commonRenderOptions,
	});
});

// GET /search
router.get("/search", authenticateToken, async (req, res) => {
	res.render("search", {
		search: parseSearchQuery(req.query),
		user: req.user,
		query: req.query,
		...commonRenderOptions,
	});
});

// GET /sub-search
router.get("/sub-search", authenticateToken, async (req, res) => {
	if (!req.query || !req.query.q) {
		res.render("sub-search", { user: req.user, ...commonRenderOptions });
	} else {
		const results = await G.searchSubreddits(
			req.query.q,
			{},
			getRedditRequestOptions(req.user),
		);
		const items = results?.items || [];
		const subs = db
			.query("SELECT subreddit FROM subscriptions WHERE user_id = $id")
			.all({ id: req.user.id })
			.map((res) => res.subreddit);
		let message = `showing ${items.length} results`;
		if (!results) message = "search failed, try again later";
		else if (items.length === 0) message = "no results found";
		res.render("sub-search", {
			items,
			subs,
			after: results?.after,
			message,
			user: req.user,
			original_query: req.query.q,
			query: req.query,
			...commonRenderOptions,
		});
	}
});

// GET /post-search
router.get("/post-search", authenticateToken, async (req, res) => {
	const search = parseSearchQuery(req.query);
	const view = req.query.view === "card" ? "card" : "compact";
	const page = {
		search,
		searchHref: (changes) => searchHref(search, changes, view),
		user: req.user,
		query: req.query,
		...commonRenderOptions,
	};
	if (!search.q) {
		return res.render("post-search", page);
	}

	const requestOptions = getRedditRequestOptions(req.user);
	const options = { sr_detail: true, ...searchRequestOptions(search) };
	// Like old reddit, the first page of a site-wide search also lists the
	// subreddits that match.
	const [results, communities] = await Promise.all([
		search.restrict
			? G.searchAll(search.q, search.subreddit, options, requestOptions)
			: G.searchSubmissions(search.q, options, requestOptions),
		search.restrict || search.after
			? null
			: G.searchSubreddits(
					search.q,
					{ limit: 3, include_over_18: search.nsfw },
					requestOptions,
				),
	]);
	const items = results?.items || [];
	items.forEach(unescapeSelfText);
	let message = `showing ${items.length} results`;
	if (!results) message = "search failed, try again later";
	else if (items.length === 0) message = "no results found";

	res.render("post-search", {
		...page,
		items,
		after: results?.after,
		communities: communities?.items || [],
		message,
		subscribedSubs: getSubscribedSubs(req.user.id),
		currentUrl: req.url,
	});
});

const SAVED_PAGE_SIZE = 25;

// GET /saved - the account's saved posts and comments, most recent save
// first. Pages continue after a save's row id, so unsaving while paging
// skips nothing.
router.get("/saved", authenticateToken, async (req, res) => {
	if (!savingEnabled(req.user)) {
		return res.redirect("/dashboard?message=saving-off");
	}
	const cursor = Number.parseInt(firstValue(req.query.after), 10);
	const before = Number.isSafeInteger(cursor) && cursor > 0 ? cursor : Number.MAX_SAFE_INTEGER;
	const rows = db
		.query(
			"SELECT id, fullname FROM saved_things WHERE user_id = $userId AND id < $before ORDER BY id DESC LIMIT $limit",
		)
		.all({ userId: req.user.id, before, limit: SAVED_PAGE_SIZE + 1 });
	const saves = rows.slice(0, SAVED_PAGE_SIZE);
	const query = {
		view: firstValue(req.query.view) === "card" ? "card" : "compact",
		count: before === Number.MAX_SAFE_INTEGER ? 0 : Math.max(0, Number.parseInt(firstValue(req.query.count), 10) || 0),
	};

	const redditRequestOptions = getRedditRequestOptions(req.user);
	const things = saves.length
		? await G.getSavedThings(saves.map((save) => save.fullname), redditRequestOptions)
		: [];
	if (!Array.isArray(things)) {
		return res.status(502).render("feed-error", {
			...feedErrorOptions(req, redditRequestOptions),
			errorTitle: "Saved posts and comments unavailable",
			errorSubject: "your saved posts and comments",
		});
	}
	for (const thing of things) {
		if (thing.kind === "t1") unescape_comment(thing);
		else unescapeSelfText(thing);
	}
	const byName = new Map(things.map((thing) => [thing.data.name, thing.data]));

	res.render("saved", {
		// What Reddit no longer returns keeps its place, so it can be unsaved.
		saves: saves.map((save) => ({
			name: save.fullname,
			id: save.fullname.slice(3),
			comment: save.fullname.startsWith("t1_"),
			thing: byName.get(save.fullname) || null,
		})),
		after: rows.length > SAVED_PAGE_SIZE ? saves[saves.length - 1].id : null,
		query,
		user: req.user,
		subscribedSubs: getSubscribedSubs(req.user.id),
		currentUrl: req.url,
		...commonRenderOptions,
	});
});

const HISTORY_KINDS = { submitted: "t3", comments: "t1" };

// GET /user/:name/submitted and /user/:name/comments - the posts or comments
// of the Reddit account the reader writes as, newest first, which the
// header's karma links. They're read with that account's credential, so any
// other account's are not found.
router.get("/user/:name/:listing", authenticateToken, async (req, res, next) => {
	if (!Object.hasOwn(HISTORY_KINDS, req.params.listing) || !req.redditWriteCredential) return next();
	const kind = HISTORY_KINDS[req.params.listing];
	const account = await getRedditAccount(req.redditWriteCredential);
	const errorOptions = {
		...feedErrorOptions(req, { authHeaders: req.redditWriteCredential }),
		errorTitle: kind === "t3" ? "Posts unavailable" : "Comments unavailable",
		errorSubject: kind === "t3" ? "your posts" : "your comments",
	};
	if (!account) return res.status(502).render("feed-error", errorOptions);
	if (account.toLowerCase() !== req.params.name.toLowerCase()) return next();

	const after = firstValue(req.query.after);
	const cursor = typeof after === "string" && /^t[13]_[a-z0-9]+$/.test(after) ? after : null;
	const query = {
		view: firstValue(req.query.view) === "card" ? "card" : "compact",
		count: cursor ? Math.max(0, Number.parseInt(firstValue(req.query.count), 10) || 0) : 0,
	};
	const page = await G.getAccountPage(account, kind, req.redditWriteCredential, { after: cursor, count: query.count });
	if (!page) return res.status(502).render("feed-error", errorOptions);
	for (const item of page.items) {
		if (item.kind === "t1") unescape_comment(item);
		else unescapeSelfText(item);
	}

	res.render("history", {
		account,
		listing: req.params.listing,
		items: page.items,
		after: page.after,
		redditAccount: account,
		query,
		user: req.user,
		subscribedSubs: getSubscribedSubs(req.user.id),
		currentUrl: req.url,
		...commonRenderOptions,
	});
});

// GET /dashboard
router.get("/dashboard", authenticateToken, async (req, res) => {
	logger.debug("Dashboard - req.user from authenticateToken:", {
		id: req.user.id,
		username: req.user.username,
		isAdmin: req.user.isAdmin,
	});

	const isAdmin = db
		.query("SELECT isAdmin FROM users WHERE id = $id and isAdmin = 1")
		.get({
			id: req.user.id,
		});
	// Admins see every invite. Anyone else sees the ones they created, if
	// any (an admin who has since lost the role), so they can still delete
	// them.
	const inviteRows = db
		.query(
			isAdmin
				? "SELECT * FROM invites"
				: "SELECT * FROM invites WHERE createdBy = $id",
		)
		.all({ id: req.user.id });
	const invites =
		isAdmin || inviteRows.length > 0
			? inviteRows.map((inv) => ({
					...inv,
					createdAt: sqliteTimestampMs(inv.createdAt),
					usedAt: sqliteTimestampMs(inv.usedAt),
				}))
			: null;

	logger.debug("Dashboard - rendering with user:", {
		infiniteScroll: req.user.infiniteScroll,
		useClassicLayout: req.user.useClassicLayout,
		themePreference: req.user.themePreference,
		highResThumbnails: req.user.highResThumbnails,
		showNsfwThumbnails: req.user.showNsfwThumbnails,
		enableSaving: req.user.enableSaving,
		followRedditCollapse: req.user.followRedditCollapse,
	});

	let redditAuthStatus = { configured: false, description: "not configured" };
	try {
		redditAuthStatus = getRedditAuthStatus(req.user.redditAuthHeaders);
	} catch (err) {
		logger.warn("Failed to read stored Reddit credential status", {
			userId: req.user.id,
			error: err?.message || String(err),
		});
	}

	res.render("dashboard", {
		cleanup: cleanupStatus(req.user.id),
		cleanupTextLength: CLEANUP_TEXT_LENGTH,
		// Named in Delete all's and Edit all's prompts.
		redditAccount: await getRedditAccount(req.redditWriteCredential),
		instanceReadOnly: instanceReadOnly(),
		invites,
		isAdmin,
		users: isAdmin
			? db.query("SELECT id, username, isAdmin FROM users ORDER BY username COLLATE NOCASE, id").all()
			: [],
		user: req.user,
		redditAuthStatus,
		redditOAuthStatus: getRedditOAuthStatus(req.user.redditOAuthAppId),
		redditAuthPrimary: normalizeRedditAuthPrimary(req.user.redditAuthPrimary),
		redditAuthPlan: describeRedditAuthPlan(req.user),
		apiKey: req.user.apiKey || null,
		apiWhitelist: describeApiWhitelist(),
		message: dashboardMessage(req.query.message),
		query: req.query,
		...commonRenderOptions,
	});
});

// POST /api-key/regenerate - mint (or rotate) the caller's API key
router.post("/api-key/regenerate", authenticateToken, async (req, res) => {
	try {
		setUserApiKey(req.user.id);
		return res.redirect("/dashboard?message=api-key-regenerated");
	} catch (err) {
		logger.error("Failed to regenerate API key", err);
		return res.redirect("/dashboard?message=api-key-regenerate-failed");
	}
});

// POST /api-key/revoke - drop the caller's API key entirely
router.post("/api-key/revoke", authenticateToken, async (req, res) => {
	try {
		clearUserApiKey(req.user.id);
		return res.redirect("/dashboard?message=api-key-revoked");
	} catch (err) {
		logger.error("Failed to revoke API key", err);
		return res.redirect("/dashboard?message=api-key-revoke-failed");
	}
});

// POST /update-preferences
router.post("/update-preferences", authenticateToken, async (req, res) => {
	const {
		infiniteScroll,
		useClassicLayout,
		themePreference,
		highResThumbnails,
		showNsfwThumbnails,
		enableSaving,
		followRedditCollapse,
		redditAuthCredential,
		redditAuthType,
		clearRedditAuth,
		shareRedditCookie,
		redditOAuthAppId,
		clearRedditOAuth,
		shareRedditOAuth,
		redditAuthPrimary,
	} = req.body;
	const infiniteScrollValue = infiniteScroll === "1" ? 1 : 0;
	const useClassicLayoutValue = useClassicLayout === "1" ? 1 : 0;
	const highResThumbnailsValue = highResThumbnails === "1" ? 1 : 0;
	const showNsfwThumbnailsValue = showNsfwThumbnails === "1" ? 1 : 0;
	const enableSavingValue = enableSaving === "1" ? 1 : 0;
	const followRedditCollapseValue = followRedditCollapse === "1" ? 1 : 0;
	const themeValue = themePreference || "auto";
	const hasRedditAuthCredentialInput =
		typeof redditAuthCredential === "string" &&
		redditAuthCredential.trim().length > 0;
	let redditAuthHeadersUpdate;
	let shareRedditCookieValue = 0;
	// A blank app ID keeps the saved one, like a blank credential.
	let redditOAuthAppIdUpdate;
	let shareRedditOAuthValue = 0;
	const redditAuthPrimaryValue = normalizeRedditAuthPrimary(redditAuthPrimary);

	try {
		if (clearRedditAuth === "1") {
			redditAuthHeadersUpdate = null;
		} else if (hasRedditAuthCredentialInput) {
			redditAuthHeadersUpdate = serializeRedditAuthHeaders(
				normalizeRedditAuthInput(redditAuthCredential, redditAuthType),
			);
		}
		if (shareRedditCookie === "1" && clearRedditAuth !== "1") {
			const headers = getRedditAuthHeaders(
				redditAuthHeadersUpdate !== undefined
					? redditAuthHeadersUpdate
					: req.user.redditAuthHeaders,
			);
			shareRedditCookieValue = headers?.cookie ? 1 : 0;
		}
	} catch (err) {
		logger.warn("Rejected invalid Reddit credential input", {
			userId: req.user.id,
			error: err?.message || String(err),
		});
		return res.redirect("/dashboard?message=reddit-credential-invalid");
	}

	try {
		if (clearRedditOAuth === "1") {
			redditOAuthAppIdUpdate = null;
		} else if (typeof redditOAuthAppId === "string" && redditOAuthAppId.trim()) {
			redditOAuthAppIdUpdate = normalizeRedditAppId(redditOAuthAppId);
		}
		const savedAppId =
			redditOAuthAppIdUpdate !== undefined ? redditOAuthAppIdUpdate : req.user.redditOAuthAppId;
		shareRedditOAuthValue = shareRedditOAuth === "1" && savedAppId ? 1 : 0;
	} catch (err) {
		logger.warn("Rejected invalid Reddit app ID", {
			userId: req.user.id,
			error: err?.message || String(err),
		});
		return res.redirect("/dashboard?message=reddit-app-id-invalid");
	}

	logger.debug("Received preferences:", {
		infiniteScroll,
		useClassicLayout,
		themePreference,
		highResThumbnails,
		showNsfwThumbnails,
		enableSaving,
		followRedditCollapse,
		hasRedditAuthCredentialInput,
		clearRedditAuth: clearRedditAuth === "1",
		computed: {
			infiniteScrollValue,
			useClassicLayoutValue,
			themeValue,
			highResThumbnailsValue,
			showNsfwThumbnailsValue,
			enableSavingValue,
			followRedditCollapseValue,
		},
		userId: req.user.id,
	});

	try {
		const redditAuthSql =
			(redditAuthHeadersUpdate !== undefined
				? ", redditAuthHeaders = $redditAuthHeaders"
				: "") +
			(redditOAuthAppIdUpdate !== undefined
				? ", redditOAuthAppId = $redditOAuthAppId"
				: "");
		const updateParams = {
			infiniteScroll: infiniteScrollValue,
			useClassicLayout: useClassicLayoutValue,
			themePreference: themeValue,
			highResThumbnails: highResThumbnailsValue,
			showNsfwThumbnails: showNsfwThumbnailsValue,
			// Older or instance-locked forms omit the field and keep the stored preference.
			readOnly: instanceReadOnly() || req.body.readOnly === undefined ? null : Number(req.body.readOnly !== "0"),
			enableSaving: enableSavingValue,
			followRedditCollapse: followRedditCollapseValue,
			shareRedditCookie: shareRedditCookieValue,
			shareRedditOAuth: shareRedditOAuthValue,
			redditAuthPrimary: redditAuthPrimaryValue,
			id: req.user.id,
		};

		if (redditAuthHeadersUpdate !== undefined) {
			updateParams.redditAuthHeaders = redditAuthHeadersUpdate;
		}
		if (redditOAuthAppIdUpdate !== undefined) {
			updateParams.redditOAuthAppId = redditOAuthAppIdUpdate;
		}

		const result = db
			.query(
				`UPDATE users SET infiniteScroll = $infiniteScroll, useClassicLayout = $useClassicLayout, themePreference = $themePreference, highResThumbnails = $highResThumbnails, showNsfwThumbnails = $showNsfwThumbnails, readOnly = COALESCE($readOnly, readOnly), enableSaving = $enableSaving, followRedditCollapse = $followRedditCollapse, shareRedditCookie = $shareRedditCookie, shareRedditOAuth = $shareRedditOAuth, redditAuthPrimary = $redditAuthPrimary${redditAuthSql} WHERE id = $id`,
			)
			.run(updateParams);

		logger.debug("Update result:", result);

		// Verify the update
		const updatedUser = db
			.query(
				"SELECT infiniteScroll, useClassicLayout, themePreference, highResThumbnails, showNsfwThumbnails, enableSaving, followRedditCollapse, redditAuthHeaders, redditOAuthAppId FROM users WHERE id = $id",
			)
			.get({ id: req.user.id });
		logger.debug("User after update:", {
			infiniteScroll: updatedUser?.infiniteScroll,
			useClassicLayout: updatedUser?.useClassicLayout,
			themePreference: updatedUser?.themePreference,
			highResThumbnails: updatedUser?.highResThumbnails,
			showNsfwThumbnails: updatedUser?.showNsfwThumbnails,
			enableSaving: updatedUser?.enableSaving,
			followRedditCollapse: updatedUser?.followRedditCollapse,
			redditAuthConfigured: Boolean(updatedUser?.redditAuthHeaders),
			redditOAuthConfigured: Boolean(updatedUser?.redditOAuthAppId),
		});

		// A new app is checked now, while its owner is looking: the token it
		// gets is kept for their requests.
		if (redditOAuthAppIdUpdate && !(await G.authorize({ oauthAppId: redditOAuthAppIdUpdate }))) {
			return res.redirect("/dashboard?message=reddit-app-no-token");
		}
		return res.redirect("/dashboard");
	} catch (err) {
		logger.error("Error updating preferences:", err);
		return res.redirect("/dashboard?message=preferences-failed");
	}
});

// A POST, so it takes the CSRF token: the session cookie comes along when
// another site links here, but a link can't make an invite.
router.post("/create-invite", authenticateAdmin, async (req, res) => {
	try {
		// An invite works like a password, so its token is 128 random bits.
		db.run("INSERT INTO invites (token, createdBy) VALUES ($token, $createdBy)", {
			token: crypto.randomBytes(16).toString("hex"),
			createdBy: req.user.id,
		});
		return res.redirect("/dashboard");
	} catch (err) {
		logger.error(err);
		return res.send("failed to create invite");
	}
});

// Admins can delete any invite, and its creator their own. A POST, so it
// takes the CSRF token: a link elsewhere can't delete one.
router.post("/delete-invite/:id", authenticateToken, async (req, res) => {
	try {
		const invite = db
			.query("SELECT id, createdBy FROM invites WHERE id = $id")
			.get({ id: req.params.id });
		if (!invite) {
			return res.status(404).send("Invite not found.");
		}
		if (!req.user.isAdmin && invite.createdBy !== req.user.id) {
			logger.warn(
				`Refused to let ${req.user.username} (${req.user.id}) delete invite ${invite.id}: not an admin or its creator`,
			);
			return res
				.status(403)
				.send("Only admins and the invite's creator can delete it.");
		}
		db.run("DELETE FROM invites WHERE id = $id", { id: invite.id });
		return res.redirect("/dashboard");
	} catch (err) {
		logger.error("Failed to delete invite", err);
		return res.send("failed to delete invite");
	}
});

function managedUser(id) {
	if (!/^[1-9][0-9]*$/.test(id)) return null;
	return db.query("SELECT id, username, isAdmin FROM users WHERE id = ?").get(id);
}

function isLastAdmin(user) {
	return user.isAdmin && db.query("SELECT COUNT(*) AS count FROM users WHERE isAdmin = 1").get().count <= 1;
}

function renderUserForm(req, res, account, options = {}) {
	return res.render("user", {
		user: req.user,
		account,
		query: {},
		remoteHeaderLogin: isRemoteHeaderLoginEnabled(),
		...commonRenderOptions,
		...options,
	});
}

router.get("/users/:id/edit", authenticateAdmin, (req, res) => {
	const account = managedUser(req.params.id);
	if (!account) return res.status(404).send("User not found.");
	return renderUserForm(req, res, account);
});

router.post("/users/:id/edit", authenticateAdmin, async (req, res) => {
	const account = managedUser(req.params.id);
	if (!account) return res.status(404).send("User not found.");
	const { username, role, password = "", confirm_password = "" } = req.body;
	const fail = (status, message) => renderUserForm(req, res.status(status), account, { message });
	if (typeof username !== "string" || !username.trim()) {
		return fail(400, "Username is required.");
	}
	if (role !== "admin" && role !== "user") {
		return fail(400, "Choose a valid role.");
	}
	if (typeof password !== "string" || typeof confirm_password !== "string" || password !== confirm_password) {
		return fail(400, "Passwords do not match.");
	}

	try {
		const passwordHash = password ? await Bun.password.hash(password) : null;
		// Recheck access and the last administrator inside the write transaction,
		// including after an optional password hash has yielded to other requests.
		const result = db.transaction(() => {
			if (!managedUser(req.user.id)?.isAdmin) return [403, "Only admins can access this route."];
			const current = managedUser(account.id);
			if (!current) return [404, "User not found."];
			if (role !== "admin" && isLastAdmin(current)) {
				return [409, "Keep at least one administrator."];
			}
			if (db.query("SELECT id FROM users WHERE username = ? AND id != ?").get(username.trim(), account.id)) {
				return [409, "That username is already in use."];
			}
			db.query(`UPDATE users SET username = $username, isAdmin = $isAdmin,
				password_hash = COALESCE($passwordHash, password_hash) WHERE id = $id`).run({
				username: username.trim(),
				isAdmin: role === "admin" ? 1 : 0,
				passwordHash,
				id: account.id,
			});
		}).immediate();
		if (result) return fail(...result);
		return res.redirect("/dashboard?message=user-updated#users");
	} catch (err) {
		logger.error("Failed to update user", err);
		return fail(500, "Failed to update user. Try again.");
	}
});

router.get("/users/:id/delete", authenticateAdmin, (req, res) => {
	const account = managedUser(req.params.id);
	if (!account) return res.status(404).send("User not found.");
	if (account.id === req.user.id) return res.status(409).send("You cannot delete your own account.");
	return renderUserForm(req, res, account, { deleting: true });
});

router.post("/users/:id/delete", authenticateAdmin, (req, res) => {
	try {
		const result = db.transaction(() => {
			// Authentication can await an SSO refresh while another admin revokes access.
			if (!managedUser(req.user.id)?.isAdmin) return [403, "Only admins can access this route."];
			const account = managedUser(req.params.id);
			if (!account) return [404, "User not found."];
			if (account.id === req.user.id) return [409, "You cannot delete your own account."];
			if (isLastAdmin(account)) return [409, "Keep at least one administrator."];
			db.query("DELETE FROM subscriptions WHERE user_id = ?").run(account.id);
			db.query("DELETE FROM saved_things WHERE user_id = ?").run(account.id);
			db.query("DELETE FROM invites WHERE createdBy = ?").run(account.id);
			db.query("DELETE FROM users WHERE id = ?").run(account.id);
		}).immediate();
		if (result) return res.status(result[0]).send(result[1]);
		return res.redirect("/dashboard?message=user-deleted#users");
	} catch (err) {
		logger.error("Failed to delete user", err);
		return res.redirect("/dashboard?message=user-delete-failed#users");
	}
});

// GET /media - wildcard catch-all route
router.get(/^\/media\/(.*)$/, authenticateToken, async (req, res) => {
	const url = req.params[0];
	const ext = url.split(".").pop().toLowerCase();
	const kind = ["jpg", "jpeg", "png", "gif", "webp"].includes(ext)
		? "img"
		: "video";
	res.render("media", { kind, url, ...commonRenderOptions });
});

router.get("/register", validateInviteToken, async (req, res) => {
	res.render("register", {
		isDisabled: false,
		token: req.query.token,
		...commonRenderOptions,
	});
});

router.post("/register", validateInviteToken, async (req, res) => {
	const { username, password, confirm_password } = req.body;

	if (!username || !password || !confirm_password) {
		return res.status(400).send("All fields are required");
	}

	const user = db
		.query("SELECT * FROM users WHERE username = $username")
		.get({ username });
	if (user) {
		return res.render("register", {
			message: `user by the name "${username}" exists, choose a different username`,
			...commonRenderOptions,
		});
	}

	if (password !== confirm_password) {
		return res.render("register", {
			message: "passwords do not match, try again",
			...commonRenderOptions,
		});
	}

	try {
		const hashedPassword = await Bun.password.hash(password);

		if (!req.isFirstUser) {
			db.query(
				"UPDATE invites SET usedAt = CURRENT_TIMESTAMP WHERE id = $id",
			).run({
				id: req.invite.id,
			});
		}

		const insertedRecord = db
			.query(
				"INSERT INTO users (username, password_hash, isAdmin, groups) VALUES ($username, $hashedPassword, $isAdmin, $groups)",
			)
			.run({
				username,
				hashedPassword,
				isAdmin: req.isFirstUser ? 1 : 0,
				groups: "[]",
			});
		const id = insertedRecord.lastInsertRowid;
		setAuthTokenCookie(res, username, id);
		res.status(200).redirect("/");
	} catch (err) {
		return res.render("register", {
			message: "error registering user, try again later",
			...commonRenderOptions,
		});
	}
});

// OIDC routes (PKCE)
router.get("/auth/oidc/login", async (req, res) => {
	logger.debug(
		`[OIDC] /auth/oidc/login hit, OIDC enabled: ${oidc.isOIDCEnabled()}`,
	);

	if (!oidc.isOIDCEnabled()) {
		logger.warn("[OIDC] OIDC not enabled, redirecting to login with bypass");
		return res.redirect("/login?bypass_oidc=true&message=oidc-not-configured");
	}

	const redirectAfterLogin = getSafeRedirectTarget(req.query.redirect, "/");
	logger.debug(
		`[OIDC] Generating authorization URL, redirectAfterLogin: ${redirectAfterLogin}`,
	);

	try {
		const {
			authorizationUrl,
			state,
			nonce,
			code_verifier,
			redirectAfterLogin: ra,
		} = await oidc.getAuthorizationUrl({
			redirectAfterLogin,
		});

		logger.debug(`[OIDC] Authorization URL generated: ${authorizationUrl}`);
		logger.debug(
			`[OIDC] Setting cookies: state, nonce, verifier (length: ${code_verifier.length}), redirect: ${ra}`,
		);

		// IMPORTANT: SameSite must be Lax (not Strict) so cookies are sent on the cross-site callback redirect.
		const cookieOptions = {
			...OIDC_COOKIE_OPTIONS,
			maxAge: 10 * 60 * 1000, // 10 minutes
		};

		res.cookie(OIDC_STATE_COOKIE, state, cookieOptions);
		res.cookie(OIDC_NONCE_COOKIE, nonce, cookieOptions);
		res.cookie(OIDC_VERIFIER_COOKIE, code_verifier, cookieOptions);
		res.cookie(OIDC_REDIRECT_COOKIE, ra, cookieOptions);

		logger.debug("[OIDC] Redirecting to IdP authorization URL");
		res.redirect(authorizationUrl);
	} catch (err) {
		logger.error("[OIDC] Failed to start OIDC login:", err);
		return res.redirect(
			"/login?bypass_oidc=true&message=oidc-start-failed",
		);
	}
});

router.get("/auth/oidc/callback", async (req, res) => {
	if (!oidc.isOIDCEnabled()) {
		return res.redirect("/login?bypass_oidc=true&message=oidc-not-configured");
	}

	const state = req.cookies?.[OIDC_STATE_COOKIE];
	const nonce = req.cookies?.[OIDC_NONCE_COOKIE];
	const code_verifier = req.cookies?.[OIDC_VERIFIER_COOKIE];
	const redirectAfterLogin = getSafeRedirectTarget(
		req.cookies?.[OIDC_REDIRECT_COOKIE],
		"/",
	);

	logger.debug("[OIDC] Callback received - cookies present:", {
		state: !!state,
		nonce: !!nonce,
		code_verifier: !!code_verifier,
	});
	if (code_verifier) {
		logger.debug(
			`[OIDC] Cookie code_verifier length: ${code_verifier.length}, first 20 chars: ${code_verifier.substring(0, 20)}...`,
		);
	}

	// Clear transient cookies regardless
	res.clearCookie(OIDC_STATE_COOKIE, OIDC_COOKIE_OPTIONS);
	res.clearCookie(OIDC_NONCE_COOKIE, OIDC_COOKIE_OPTIONS);
	res.clearCookie(OIDC_VERIFIER_COOKIE, OIDC_COOKIE_OPTIONS);
	res.clearCookie(OIDC_REDIRECT_COOKIE, OIDC_COOKIE_OPTIONS);

	try {
		if (!state || !nonce || !code_verifier) {
			logger.warn(
				"OIDC callback missing cookies - state:",
				!!state,
				"nonce:",
				!!nonce,
				"code_verifier:",
				!!code_verifier,
			);
			return res.redirect(
				"/login?bypass_oidc=true&message=oidc-session-expired",
			);
		}

		const { tokenSet, claims } = await oidc.handleCallback(req, {
			state,
			nonce,
			code_verifier,
		});

		// handleCallback already validates that sub exists, so we can use it directly
		const sub = claims.sub;
		logger.info(`[OIDC] Callback successful for sub: ${sub}`);

		const groups = oidc.extractGroupsFromClaims(claims);
		if (!oidc.isAllowedByGroups(groups)) {
			return res.redirect(
				"/login?bypass_oidc=true&message=oidc-group-missing",
			);
		}

		const isFirstUser = db.query("SELECT 1 FROM users LIMIT 1").get() === null;
		const firstUserAdmin =
			process.env.OIDC_FIRST_USER_ADMIN === undefined
				? true
				: String(process.env.OIDC_FIRST_USER_ADMIN).toLowerCase() === "true" ||
					process.env.OIDC_FIRST_USER_ADMIN === "1";

		let isAdmin = oidc.isAdminFromClaims(claims, groups) ? 1 : 0;
		if (isFirstUser && firstUserAdmin) isAdmin = 1;

		const autoRegister =
			process.env.OIDC_AUTO_REGISTER === undefined
				? true
				: String(process.env.OIDC_AUTO_REGISTER).toLowerCase() === "true" ||
					process.env.OIDC_AUTO_REGISTER === "1";

		const user = db
			.query("SELECT * FROM users WHERE oidc_sub = $sub")
			.get({ sub });

		const expiresAt = oidc.computeExpiresAtSeconds(tokenSet);
		const encRefresh = tokenSet.refresh_token
			? oidc.encryptRefreshToken(tokenSet.refresh_token)
			: null;

		if (!user) {
			// Check if there's an existing user with matching username (account linking)
			let desiredUsername = oidc.resolveUsernameFromClaims(claims) || sub;
			desiredUsername = String(desiredUsername).trim();

			const existingByUsername = db
				.query("SELECT * FROM users WHERE username = $username")
				.get({
					username: desiredUsername,
				});

			// An account linked to another OIDC identity stays its own: a new
			// identity with the same username (someone given a former user's
			// name at the provider, say) can't take it over.
			if (existingByUsername?.oidc_sub) {
				logger.warn(
					`[OIDC] Refused sub ${sub}: the username '${desiredUsername}' belongs to an account linked to another OIDC identity`,
				);
				return res.redirect(
					"/login?bypass_oidc=true&message=oidc-name-taken",
				);
			}

			if (existingByUsername) {
				// Link existing password account to OIDC
				logger.info(
					`Linking existing user '${desiredUsername}' to OIDC sub: ${sub}`,
				);

				db.query(
					"UPDATE users SET oidc_sub = $sub, oidc_refresh_token = $rt, oidc_token_expires_at = $exp, isAdmin = $isAdmin, groups = $groups WHERE id = $id",
				).run({
					sub,
					rt: encRefresh,
					exp: expiresAt,
					isAdmin,
					groups: JSON.stringify(groups),
					id: existingByUsername.id,
				});

				setAuthTokenCookie(
					res,
					existingByUsername.username,
					existingByUsername.id,
				);
				return res.redirect(redirectAfterLogin);
			}

			// No existing user - create new if auto-register enabled
			if (!autoRegister) {
				return res.redirect(
					"/login?bypass_oidc=true&message=oidc-not-registered",
				);
			}

			const randomPassword = generateRandomPassword(52);
			const hashedPassword = await Bun.password.hash(randomPassword);

			const insertedRecord = db
				.query(
					"INSERT INTO users (username, password_hash, isAdmin, oidc_sub, oidc_refresh_token, oidc_token_expires_at, groups) VALUES ($username, $hashedPassword, $isAdmin, $oidc_sub, $oidc_refresh_token, $oidc_token_expires_at, $groups)",
				)
				.run({
					username: desiredUsername,
					hashedPassword,
					isAdmin,
					oidc_sub: sub,
					oidc_refresh_token: encRefresh,
					oidc_token_expires_at: expiresAt,
					groups: JSON.stringify(groups),
				});

			const userId = insertedRecord.lastInsertRowid;
			logger.info(
				`Created new OIDC user '${desiredUsername}' with sub: ${sub}`,
			);
			setAuthTokenCookie(res, desiredUsername, userId);
			return res.redirect(redirectAfterLogin);
		}

		// Existing OIDC user: update admin/groups and rotate refresh token if provided
		const baseSql =
			"UPDATE users SET isAdmin = $isAdmin, groups = $groups, oidc_token_expires_at = $exp";
		const sql = encRefresh
			? `${baseSql}, oidc_refresh_token = $rt WHERE id = $id`
			: `${baseSql} WHERE id = $id`;

		const params = {
			isAdmin,
			groups: JSON.stringify(groups),
			exp: expiresAt,
			id: user.id,
		};
		if (encRefresh) params.rt = encRefresh;

		db.query(sql).run(params);

		setAuthTokenCookie(res, user.username, user.id);
		return res.redirect(redirectAfterLogin);
	} catch (err) {
		logger.error("OIDC callback failed", err);
		return res.redirect("/login?bypass_oidc=true&message=oidc-failed");
	}
});

// GET /login
router.get("/login", async (req, res, next) => {
	const redirectTo = getRequestedRedirect(req);
	const bypassOidc =
		String(req.query.bypass_oidc || "").toLowerCase() === "true" ||
		req.query.bypass_oidc === "1";
	let message = loginMessage(req.query.message);

	const session = getAuthSession(req);
	if (session.status === "ok") {
		return res.redirect("/");
	}

	if (session.status === "expired") {
		clearAuthTokenCookie(res);
		if (!message) {
			message = loginMessage("session-expired");
		}
	} else if (session.status === "invalid") {
		logger.warn("Ignoring invalid auth token on /login", session.error);
		clearAuthTokenCookie(res);
	} else if (session.status === "missing_user") {
		logger.debug(
			"Clearing auth token for missing user on /login:",
			session.decoded?.username,
		);
		clearAuthTokenCookie(res);
		if (!message) {
			message = loginMessage("user-not-found");
		}
	} else if (session.status === "db_error") {
		logger.error("Failed to validate auth token on /login:", session.error);
		return res.render("login", {
			message: message || loginMessage("database-error"),
			oidcEnabled: oidc.isOIDCEnabled(),
			redirect: redirectTo,
			bypassOidc: true,
			...commonRenderOptions,
		});
	}

	// Priority 1: OIDC
	if (oidc.isOIDCEnabled() && !bypassOidc) {
		logger.debug(
			`[LOGIN] OIDC enabled, redirecting to /auth/oidc/login with redirect=${redirectTo}`,
		);
		return res.redirect(
			`/auth/oidc/login?redirect=${encodeURIComponent(redirectTo)}`,
		);
	}

	// Priority 2: Remote Header SSO
	if (canUseRemoteHeaderLogin(req)) {
		return loginViaHeaders(req, res, next);
	}
	if (isRemoteHeaderLoginEnabled() && getRemoteHeaderUser(req)) {
		logger.warn(
			"Remote header login header ignored because request source is not trusted",
		);
	}

	// Priority 3: Manual login
	return res.render("login", {
		message,
		oidcEnabled: oidc.isOIDCEnabled(),
		redirect: redirectTo,
		bypassOidc,
		...commonRenderOptions,
	});
});

// POST /login (form submission)
router.post("/login", async (req, res) => {
	const { username, password } = req.body;

	if (
		typeof username !== "string" ||
		typeof password !== "string" ||
		!username ||
		!password
	) {
		return res.render("login", {
			message: "Both username and password are required.",
		});
	}

	// req.ip is the client's own address only behind a trusted proxy (see
	// REVERSE_PROXY_WHITELIST); otherwise it's the direct peer's.
	const address = req.ip || req.socket?.remoteAddress || "unknown";
	// Logged as typed, up to a point: a failed sign-in's name is the sender's.
	const loggedName = JSON.stringify(username.slice(0, 100));
	if (isLoginBlocked(address, username)) {
		logger.warn(
			`Refused sign-in for user ${loggedName} from ${address}: too many failed sign-ins`,
		);
		return res.status(429).render("login", {
			message: "Too many failed sign-ins. Try again in 15 minutes.",
		});
	}

	const user = db
		.query("SELECT * FROM users WHERE username = $username")
		.get({ username });

	if (user && (await Bun.password.verify(password, user.password_hash))) {
		clearLoginFailures(address, username);
		try {
			setAuthTokenCookie(res, username, user.id);
			const redirectTo = getRequestedRedirect(req);
			return res.redirect(redirectTo);
		} catch (error) {
			logger.error("Error signing JWT:", error);
			res.render("login", {
				message: "Something went wrong, try again later.",
			});
		}
	} else {
		recordLoginFailure(address, username);
		logger.warn(`Failed sign-in for user ${loggedName} from ${address}`);
		res.render("login", { message: "Invalid credentials, try again." });
	}
});

// GET /logout (clear JWT and log out user)
router.get("/logout", (req, res) => {
	clearAuthTokenCookie(res);
	res.redirect("/login");
});

// POST /save and /unsave take a post's or comment's fullname. Asking for
// the state it's already in succeeds too, so a page left open in another tab
// still ends up showing the right label.
router.post("/save", authenticateToken, async (req, res) => {
	if (!savingEnabled(req.user)) {
		return res.status(403).send("Saving is turned off");
	}
	const name = sanitizeSavedName(req.body?.id);
	if (!name) {
		return res.status(400).send("Invalid post or comment");
	}
	try {
		db.query(
			"INSERT INTO saved_things (user_id, fullname, saved_at) VALUES ($userId, $name, $savedAt) ON CONFLICT(user_id, fullname) DO NOTHING",
		).run({ userId: req.user.id, name, savedAt: Math.floor(Date.now() / 1000) });
		return res.status(200).send("Saved");
	} catch (error) {
		logger.error("Error saving", { name, error: error?.message || String(error) });
		return res.status(500).send("Failed to save");
	}
});

router.post("/unsave", authenticateToken, async (req, res) => {
	if (!savingEnabled(req.user)) {
		return res.status(403).send("Saving is turned off");
	}
	const name = sanitizeSavedName(req.body?.id);
	if (!name) {
		return res.status(400).send("Invalid post or comment");
	}
	try {
		db.query("DELETE FROM saved_things WHERE user_id = $userId AND fullname = $name").run({
			userId: req.user.id,
			name,
		});
		return res.status(200).send("Unsaved");
	} catch (error) {
		logger.error("Error unsaving", { name, error: error?.message || String(error) });
		return res.status(500).send("Failed to unsave");
	}
});

// POST /subscribe
router.post("/subscribe", authenticateToken, async (req, res) => {
	const subreddit = sanitizeSingleSubreddit(req.body?.subreddit);
	const user = req.user;
	if (!subreddit) {
		return res.status(400).send("Invalid subreddit");
	}
	const existingSubscription = db
		.query(
			"SELECT * FROM subscriptions WHERE user_id = $id AND subreddit = $subreddit",
		)
		.get({ id: user.id, subreddit });
	if (existingSubscription) {
		res.status(400).send("Already subscribed to this subreddit");
	} else {
		db.query(
			"INSERT INTO subscriptions (user_id, subreddit) VALUES ($id, $subreddit)",
		).run({ id: user.id, subreddit });
		res.status(201).send("Subscribed successfully");
	}
});

router.post("/unsubscribe", authenticateToken, async (req, res) => {
	const subreddit = sanitizeSingleSubreddit(req.body?.subreddit);
	const user = req.user;
	if (!subreddit) {
		return res.status(400).send("Invalid subreddit");
	}
	const existingSubscription = db
		.query(
			"SELECT * FROM subscriptions WHERE user_id = $id AND subreddit = $subreddit",
		)
		.get({ id: user.id, subreddit });
	if (existingSubscription) {
		db.query(
			"DELETE FROM subscriptions WHERE user_id = $id AND subreddit = $subreddit",
		).run({ id: user.id, subreddit });
		res.status(200).send("Unsubscribed successfully");
	} else {
		res.status(400).send("Subscription not found");
	}
});

// Unsubscribe from all subreddits
router.post("/unsubscribe-all", authenticateToken, async (req, res) => {
	const user = req.user;
	try {
		const result = db
			.query("DELETE FROM subscriptions WHERE user_id = $id")
			.run({ id: user.id });

		res.status(200).json({
			message: "All subscriptions removed",
			count: result.changes,
		});
	} catch (error) {
		logger.error("Error removing all subscriptions", error);
		res.status(500).send("Failed to remove subscriptions");
	}
});

// Bulk subscribe to multiple subreddits
router.post("/subscribe-bulk", authenticateToken, async (req, res) => {
	const { subreddits } = req.body;
	const user = req.user;

	if (!Array.isArray(subreddits) || subreddits.length === 0) {
		return res.status(400).json({
			error: "Invalid request: subreddits must be a non-empty array",
		});
	}

	const results = {
		added: [],
		skipped: [], // Already subscribed
		failed: [],
	};

	for (const subreddit of subreddits) {
		const safeSubreddit = sanitizeSingleSubreddit(subreddit);
		if (!safeSubreddit) {
			results.failed.push(subreddit);
			continue;
		}

		try {
			const existingSubscription = db
				.query(
					"SELECT * FROM subscriptions WHERE user_id = $id AND subreddit = $subreddit",
				)
				.get({ id: user.id, subreddit: safeSubreddit });

			if (existingSubscription) {
				results.skipped.push(safeSubreddit);
			} else {
				db.query(
					"INSERT INTO subscriptions (user_id, subreddit) VALUES ($id, $subreddit)",
				).run({ id: user.id, subreddit: safeSubreddit });
				results.added.push(safeSubreddit);
			}
		} catch (error) {
			logger.error("Error subscribing to subreddit", {
				subreddit: safeSubreddit,
				error: error?.message || String(error),
			});
			results.failed.push(safeSubreddit);
		}
	}

	res.status(200).json(results);
});

// Offline fallback page
router.get("/offline", (req, res) => {
	const user = req.user || { themePreference: "auto", useClassicLayout: 0 };
	res.render("offline", { user });
});

module.exports = router;

// Listings entity-escape text sources as well as HTML. The sources are
// decoded for edit, which opens with the text as written.
function unescape_submission(response) {
	const post = response.submission.data;
	const comments = response.comments;

	unescapeSelfText(post);
	if (typeof post.selftext === "string") post.selftext = he.decode(post.selftext);
	comments.forEach(unescape_comment);

	return { post, comments };
}

function unescape_comment(comment) {
	if (comment.data.body_html) {
		comment.data.body_html = he.decode(comment.data.body_html);
	}
	if (typeof comment.data.body === "string") {
		comment.data.body = he.decode(comment.data.body);
	}
	if (comment.data.replies) {
		if (comment.data.replies.data) {
			if (comment.data.replies.data.children) {
				comment.data.replies.data.children.forEach(unescape_comment);
			}
		}
	}
}
