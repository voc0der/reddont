// Browser-only routes mounted after session authentication and CSRF checks.
const express = require("express");
const he = require("he");
const { Geddit } = require("../geddit");
const { instanceReadOnly } = require("../redditAuth");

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
// entity-escaped, so that is decoded once, like listing bodies are.
function newComment(thing) {
	const data = thing?.data;
	if (thing?.kind !== "t1" || !data || typeof data.body_html !== "string") return null;
	return {
		kind: "t1",
		data: {
			...data,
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
	const comment = newComment(result.thing) || newComment(await reddit.getWrittenComment(result.id, req.redditWriteCredential));
	if (!comment) return res.json({ location });
	res.render("comments_fragment", {
		comments: [comment],
		parent_id: postId,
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
