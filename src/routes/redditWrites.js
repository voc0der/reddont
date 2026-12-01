// Browser-only routes mounted after session authentication and CSRF checks.
const express = require("express");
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

router.get("/reply/:postId/:commentId", (req, res) => composer(req, res, {}));
router.post("/reply/:postId/:commentId", async (req, res) => {
	const text = field(req.body?.text);
	if (!text.trim() || text.length > 10000) return composer(req, res, { text }, "Enter a reply of up to 10,000 characters.", 400);
	const result = await reddit.write("comment", { thing_id: `t1_${req.params.commentId}`, text }, req.redditWriteCredential);
	if (result.error) return composer(req, res, { text }, result.error, result.status);
	res.redirect(303, `/comments/${req.params.postId}/comment/${result.id}`);
});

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
