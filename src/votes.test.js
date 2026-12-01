const { test, expect } = require("bun:test");
const fs = require("node:fs");
const path = require("node:path");
const source = fs.readFileSync(path.join(__dirname, "public", "votes.js"), "utf8");

test("votes change both sets of arrows and scores only after Reddit confirms", async () => {
	let click;
	const alerts = [], updates = [], requests = [];
	// The same vote appears in both the phone and desktop layouts.
	const arrows = ["1", "-1", "1", "-1"].map(value => ({
		value, pressed: "false", dataset: { voteId: "t1_abc" },
		getAttribute() { return this.pressed; },
		setAttribute(_name, state) { this.pressed = state; },
		closest() { return this; },
		dispatchEvent(event) { updates.push(event.detail); },
	}));
	const scores = ["mobile", "comment", "post"].map(layout => ({
		dataset: { score: "12345" }, classList: { contains: () => layout === "mobile" },
		closest: () => layout === "comment",
	}));
	const document = {
		addEventListener(_name, callback) { click = callback; },
		querySelector: () => ({ content: "csrf" }),
		querySelectorAll: selector => selector.startsWith("button[") ? arrows : scores,
	};
	let response;
	new Function("document", "window", "CSS", "fetch", source)(
		document, { alert: message => alerts.push(message) }, { escape: id => id },
		(url, options) => {
			requests.push({ url, fields: Object.fromEntries(options.body), csrf: options.headers["X-CSRF-Token"] });
			return response;
		},
	);
	const press = target => click({ target, preventDefault() {} });
	const pending = Promise.withResolvers();
	response = pending.promise;
	const firstVote = press(arrows[0]);
	expect(arrows.every(arrow => arrow.disabled)).toBe(true);
	await press(arrows[1]);
	expect(requests).toHaveLength(1);
	expect(arrows.every(arrow => arrow.pressed === "false")).toBe(true);
	pending.resolve(new Response(null, { status: 204 }));
	await firstVote;
	expect(arrows.map(arrow => arrow.pressed)).toEqual(["true", "false", "true", "false"]);
	expect(scores.map(score => score.textContent)).toEqual(["12.3K", "12346 points", "12.3k"]);
	expect(requests[0]).toEqual({ url: "/reddit/vote", fields: { id: "t1_abc", dir: "1" }, csrf: "csrf" });

	await press(arrows[3]); // Switch from an upvote to a downvote.
	expect(scores[1].textContent).toBe("12344 points");
	await press(arrows[1]); // Remove the downvote from the other layout.
	expect(arrows.every(arrow => arrow.pressed === "false")).toBe(true);
	expect(updates.map(update => update.dir)).toEqual(["1", "-1", "0"]);

	response = new Response("This instance is read-only.", { status: 403, headers: { "Content-Type": "text/plain; charset=utf-8" } });
	await press(arrows[0]);
	expect(alerts).toEqual(["This instance is read-only."]);
	expect(scores[1].textContent).toBe("12345 points");
	expect(updates).toHaveLength(3);
	expect(arrows.every(arrow => !arrow.disabled && arrow.pressed === "false")).toBe(true);
});
