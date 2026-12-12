// Browser-only routes mounted after session authentication and CSRF checks.
const express = require("express");
const he = require("he");
const { Geddit } = require("../geddit");
const { getRedditAccount } = require("../redditAccount");
const { instanceReadOnly } = require("../redditAuth");
const { MAX_TEXT_LENGTH, cleanupStatus, startCleanup, stopCleanup } = require("../redditCleanup");

const router = express.Router();
const reddit = new Geddit();

router.use((req, res, next) => {
	res.set("Cache-Control", "no-store");
	if (req.redditWriteCredential) return next();
	const message = instanceReadOnly() ? "This instance is read-only." :
		"To write on Reddit, save your own session cookie or bearer token and uncheck Read-only in Preferences.";
	return res.status(403).type("text").send(message);
});

function composer(req, res, draft, error, status = 200) {
	return res.status(status).render("compose", {
		user: req.user, query: req.query, theme: process.env.REDDONT_THEME,
		draft, error, postId: req.params.postId, commentId: req.params.commentId,
	});
}

function field(value) {
	return typeof value === "string" ? value : "";
}

router.get("/submit", (req, res) => composer(req, res, { sr: field(req.query.sr) }));

router.post("/submit", async (req, res) => {
	const body = req.body || {};
	const sr = field(body.sr).trim().replace(/^r\//i, "");
	const title = field(body.title).trim();
	const text = field(body.text);
	const url = field(body.url).trim();
	const draft = { sr, title, kind: field(body.kind), text, url };
	let error;
	if (!/^[A-Za-z0-9_]{1,21}$/.test(sr) || /^(all|popular)$/i.test(sr)) error = "Enter a single community name.";
	else if (!title || title.length > 300) error = "Enter a title of up to 300 characters.";
	else if (draft.kind === "link") {
		if (!URL.canParse(url) || !["https:", "http:"].includes(new URL(url).protocol)) error = "Enter an HTTP or HTTPS link.";
	} else if (draft.kind !== "self" || text.length > 40000) error = "Choose a text or link post. Text can be up to 40,000 characters.";
	if (error) return composer(req, res, draft, error, 400);
	const fields = { sr, title, kind: draft.kind, ...(draft.kind === "link" ? { url } : { text }) };
	const result = await reddit.write("submit", fields, req.redditWriteCredential);
	if (result.error) return composer(req, res, draft, result.error, result.status);
	res.redirect(303, `/comments/${result.id}`);
});

router.param("postId", validateId);
router.param("commentId", validateId);
function validateId(req, res, next, value) {
	if (!/^[a-z0-9]{1,20}$/.test(value)) return res.status(400).send("Invalid Reddit ID.");
	next();
}

// Writes ask for raw_json, so a comment oauth.reddit.com sends back has its
// body as HTML. One read back from a listing, as for cookies, comes
// entity-escaped, so that is decoded once, like listing bodies are. So is
// its source, which edit starts from; `raw` says it came unescaped.
function newComment(thing, raw = false) {
	const data = thing?.data;
	if (thing?.kind !== "t1" || !data || typeof data.body_html !== "string") return null;
	return {
		kind: "t1",
		data: {
			...data,
			body: typeof data.body === "string" && !raw ? he.decode(data.body) : data.body,
			body_html: data.body_html.startsWith("&lt;") ? he.decode(data.body_html) : data.body_html,
			created: Number.isFinite(data.created) ? data.created : Date.now() / 1000,
			replies: "",
		},
	};
}

// A reply to a comment, or, without a comment ID, a comment on the post
// itself. The form a comment opens under itself, and the one at the top of
// a post's comments, ask for JSON and show the new comment in place. Without
// scripts, the same forms post here and go on to the new comment's thread.
async function postComment(req, res) {
	const { postId, commentId } = req.params;
	const inline = req.get("accept") === "application/json";
	const text = field(req.body?.text);
	const fail = (error, status) => inline ? res.status(status).json({ error }) : composer(req, res, { text }, error, status);
	if (!text.trim() || text.length > 10000) {
		return fail(`Enter a ${commentId ? "reply" : "comment"} of up to 10,000 characters.`, 400);
	}
	const thingId = commentId ? `t1_${commentId}` : `t3_${postId}`;
	const result = await reddit.write("comment", { thing_id: thingId, text }, req.redditWriteCredential);
	if (result.error) return fail(result.error, result.status);
	const location = `/comments/${postId}/comment/${result.id}`;
	if (!inline) return res.redirect(303, location);
	const comment = newComment(result.thing, true) || newComment(await reddit.getWrittenComment(result.id, req.redditWriteCredential));
	if (!comment) return res.json({ location });
	res.render("comments_fragment", {
		comments: [comment],
		parent_id: postId,
		// Its author is the account that wrote it: the reader's.
		redditAccount: comment.data.author,
		// A comment on the post leads the discussion; a reply nests at least
		// one level down.
		depth: commentId ? Math.max(1, Math.min(1000, Math.floor(Number(req.body.depth)) || 1)) : 0,
		user: req.user,
		theme: process.env.REDDONT_THEME,
	}, (err, html) => res.json(err ? { location } : { html }));
}

router.get("/reply/:postId", (req, res) => composer(req, res, {}));
router.post("/reply/:postId", postComment);
router.get("/reply/:postId/:commentId", (req, res) => composer(req, res, {}));
router.post("/reply/:postId/:commentId", postComment);

// Edit and delete act on the reader's own posts and comments: the comment
// given commentId, or else the post. Reddit refuses anyone else's, so
// reddont sends what it is asked and reports Reddit's answer.
function thingName(params) {
	return params.commentId ? `t1_${params.commentId}` : `t3_${params.postId}`;
}

function threadPath(params) {
	return params.commentId ? `/comments/${params.postId}/comment/${params.commentId}` : `/comments/${params.postId}`;
}

// A post's or comment's text: its source and its HTML. Listings
// entity-escape both; write answers, which ask for raw_json, don't, and
// `raw` says so. Null when the thing isn't the kind asked for, or isn't text.
function thingText(thing, params, raw = false) {
	const data = thing?.data;
	if (thing?.kind !== (params.commentId ? "t1" : "t3") || !data) return null;
	if (!params.commentId && data.is_self !== true) return null;
	const decode = (value) => (raw ? value : he.decode(value));
	const source = typeof data.body === "string" ? data.body : data.selftext;
	const html = params.commentId ? data.body_html : data.selftext_html;
	return {
		source: typeof source === "string" ? decode(source) : null,
		// A post edited to no text has no HTML.
		html: typeof html === "string" ? (html.startsWith("&lt;") ? he.decode(html) : html) :
			!params.commentId && source === "" ? "" : null,
	};
}

function editor(req, res, options, status = 200) {
	return res.status(status).render("edit", {
		user: req.user, query: req.query, theme: process.env.REDDONT_THEME,
		postId: req.params.postId, commentId: req.params.commentId, ...options,
	});
}

// Without scripts, edit opens this page with the text as Reddit has it.
async function editPage(req, res) {
	const thing = await reddit.getWrittenThing(thingName(req.params), req.redditWriteCredential);
	const text = thingText(thing, req.params);
	if (!thing) return editor(req, res, { editing: true, text: "", error: "Reddit did not return this. Try again later." }, 502);
	if (text?.source == null) return editor(req, res, { editing: true, text: "", error: "Only comments and text posts can be edited." }, 400);
	editor(req, res, { editing: true, text: text.source });
}

// The form edit opens in place asks for JSON and gets the new text's HTML
// back to show there. Without scripts, the page posts here too and goes on
// to the thread.
async function editThing(req, res) {
	const inline = req.get("accept") === "application/json";
	const text = field(req.body?.text);
	const comment = Boolean(req.params.commentId);
	const fail = (error, status) => inline ? res.status(status).json({ error }) : editor(req, res, { editing: true, text, error }, status);
	if ((comment && !text.trim()) || text.length > (comment ? 10000 : 40000)) {
		return fail(comment ? "Enter a comment of up to 10,000 characters." : "Text can be up to 40,000 characters.", 400);
	}
	const name = thingName(req.params);
	const result = await reddit.write("editusertext", { thing_id: name, text }, req.redditWriteCredential);
	if (result.error) return fail(result.error, result.status);
	const location = threadPath(req.params);
	if (!inline) return res.redirect(303, location);
	const html = thingText(result.thing, req.params, true)?.html ??
		thingText(await reddit.getWrittenThing(name, req.redditWriteCredential), req.params)?.html;
	if (html == null) return res.json({ location });
	res.render("edited_fragment", { html }, (err, out) => res.json(err ? { location } : { html: out, text }));
}

router.get("/edit/:postId", editPage);
router.post("/edit/:postId", editThing);
router.get("/edit/:postId/:commentId", editPage);
router.post("/edit/:postId/:commentId", editThing);

// Delete asks first: in the page, a prompt; without scripts, this page.
function deletePage(req, res) {
	editor(req, res, { deleting: true });
}

async function deleteThing(req, res) {
	const inline = req.get("accept") === "application/json";
	const result = await reddit.write("del", { id: thingName(req.params) }, req.redditWriteCredential);
	if (result.error) return inline ? res.status(result.status).json({ error: result.error }) :
		editor(req, res, { deleting: true, error: result.error }, result.status);
	// The thread shows the post or comment as Reddit now has it, deleted.
	if (!inline) return res.redirect(303, threadPath(req.params));
	res.json({ deleted: true });
}

router.get("/delete/:postId", deletePage);
router.post("/delete/:postId", deleteThing);
router.get("/delete/:postId/:commentId", deletePage);
router.post("/delete/:postId/:commentId", deleteThing);

// Delete all and Edit all, from the dashboard (src/redditCleanup.js). The
// dashboard asks for confirmation with a prompt and sends confirmed=1;
// without scripts the request comes here unconfirmed, and this page asks.
router.post("/cleanup", async (req, res) => {
	const body = req.body || {};
	const action = ["delete", "edit"].includes(body.action) ? body.action : null;
	const text = field(body.text);
	const includeComments = body.includeComments === "1";
	if (!action) return res.status(400).type("text").send("Choose delete or edit.");
	if (action === "edit" && (!text.trim() || text.length > MAX_TEXT_LENGTH)) {
		return res.redirect(303, "/dashboard?message=cleanup-text-invalid#reddit-cleanup");
	}
	if (body.confirmed !== "1") {
		return res.render("cleanup", {
			user: req.user, query: req.query, theme: process.env.REDDONT_THEME,
			action, text, includeComments, account: await getRedditAccount(req.redditWriteCredential),
		});
	}
	const started = startCleanup(req.user.id, req.redditWriteCredential, { action, text, includeComments });
	res.redirect(303, `/dashboard?message=${started ? "cleanup-started" : "cleanup-running"}#reddit-cleanup`);
});

router.post("/cleanup/stop", (req, res) => {
	stopCleanup(req.user.id);
	res.redirect(303, "/dashboard?message=cleanup-stopping#reddit-cleanup");
});

// The dashboard follows a running job's progress here.
router.get("/cleanup/status", (req, res) => res.json(cleanupStatus(req.user.id)));

router.post("/vote", async (req, res) => {
	const { id, dir } = req.body || {};
	if (typeof id !== "string" || !/^t[13]_[a-z0-9]{1,20}$/.test(id) || !["1", "-1", "0"].includes(dir)) {
		return res.status(400).type("text").send("Invalid vote.");
	}
	const result = await reddit.write("vote", { id, dir }, req.redditWriteCredential);
	if (result.error) return res.status(result.status).type("text").send(result.error);
	res.sendStatus(204);
});

module.exports = router;
