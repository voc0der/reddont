const { test, expect } = require("bun:test");
const fs = require("node:fs");
const path = require("node:path");
const source = fs.readFileSync(path.join(__dirname, "../src/public", "votes.js"), "utf8");

// The same vote appears in both the phone and desktop layouts.
function voteDom(id = "t1_abc", score = "12345") {
	const arrows = ["1", "-1", "1", "-1"].map(value => ({
		value, pressed: "false", dataset: { voteId: id },
		getAttribute() { return this.pressed; },
		setAttribute(_name, state) { this.pressed = state; },
		closest() { return this; },
	}));
	const scores = ["mobile", "comment", "post"].map(layout => ({
		dataset: { score }, classList: { contains: () => layout === "mobile" },
		closest: () => layout === "comment",
	}));
	return { arrows, scores };
}

function loadVotes({ dom, fetch = () => { throw new Error("Unexpected request"); }, storage = new Map() }) {
	const listeners = {}, alerts = [];
	const document = {
		addEventListener(name, callback) { listeners[name] = callback; },
		querySelector: () => ({ content: "csrf" }),
		querySelectorAll: selector => {
			const id = selector.match(/"([^"]+)"/)[1];
			const matching = dom.filter(things => things.arrows[0].dataset.voteId === id);
			return matching.flatMap(things => selector.startsWith("button[") ? things.arrows : things.scores);
		},
	};
	const sessionStorage = {
		getItem: key => storage.get(key) ?? null,
		setItem: (key, value) => storage.set(key, value),
	};
	new Function("document", "window", "fetch", "sessionStorage", "addEventListener", source)(
		document, { alert: message => alerts.push(message) }, fetch, sessionStorage,
		(name, callback) => { listeners[`window:${name}`] = callback; },
	);
	return {
		alerts, storage,
		press: target => listeners.click({ target, preventDefault() {} }),
		pageshow: persisted => listeners["window:pageshow"]({ persisted }),
		remembered: () => JSON.parse(storage.get("reddont:votes") ?? "{}"),
	};
}

test("votes change both sets of arrows and scores only after Reddit confirms", async () => {
	const { arrows, scores } = voteDom();
	const requests = [];
	let response;
	const votes = loadVotes({
		dom: [{ arrows, scores }],
		fetch: (url, options) => {
			requests.push({ url, fields: Object.fromEntries(options.body), csrf: options.headers["X-CSRF-Token"] });
			return response;
		},
	});
	const pending = Promise.withResolvers();
	response = pending.promise;
	const firstVote = votes.press(arrows[0]);
	expect(arrows.every(arrow => arrow.disabled)).toBe(true);
	await votes.press(arrows[1]);
	expect(requests).toHaveLength(1);
	expect(arrows.every(arrow => arrow.pressed === "false")).toBe(true);
	expect(votes.remembered()).toEqual({});
	pending.resolve(new Response(null, { status: 204 }));
	await firstVote;
	expect(arrows.map(arrow => arrow.pressed)).toEqual(["true", "false", "true", "false"]);
	expect(scores.map(score => score.textContent)).toEqual(["12.3K", "12346 points", "12.3k"]);
	expect(requests[0]).toEqual({ url: "/reddit/vote", fields: { id: "t1_abc", dir: "1" }, csrf: "csrf" });
	expect(votes.remembered()).toEqual({ t1_abc: "1" });

	response = new Response(null, { status: 204 });
	await votes.press(arrows[3]); // Switch from an upvote to a downvote.
	expect(scores[1].textContent).toBe("12344 points");
	expect(votes.remembered()).toEqual({ t1_abc: "-1" });
	await votes.press(arrows[1]); // Remove the downvote from the other layout.
	expect(arrows.every(arrow => arrow.pressed === "false")).toBe(true);
	expect(scores[1].textContent).toBe("12345 points");
	expect(votes.remembered()).toEqual({ t1_abc: "0" });

	response = new Response("This instance is read-only.", { status: 403, headers: { "Content-Type": "text/plain; charset=utf-8" } });
	await votes.press(arrows[0]);
	expect(votes.alerts).toEqual(["This instance is read-only."]);
	expect(scores[1].textContent).toBe("12345 points");
	expect(votes.remembered()).toEqual({ t1_abc: "0" });
	expect(arrows.every(arrow => !arrow.disabled && arrow.pressed === "false")).toBe(true);
});

test("a page restored from memory catches up with votes cast elsewhere", () => {
	const upvoted = voteDom("t3_up", "10");
	const switched = voteDom("t1_switch", "7");
	switched.arrows[0].pressed = switched.arrows[2].pressed = "true"; // Loaded upvoted.
	const unchanged = voteDom("t3_same", "4");
	unchanged.arrows[1].pressed = unchanged.arrows[3].pressed = "true"; // Loaded downvoted.
	const storage = new Map([["reddont:votes", JSON.stringify({
		t3_up: "1", t1_switch: "-1", t3_same: "-1", t3_absent: "1",
		'"],*[data-x="': "1", t3_bad: "2",
	})]]);
	const votes = loadVotes({ dom: [upvoted, switched, unchanged], storage });

	votes.pageshow(false); // A fresh page already shows Reddit's votes.
	expect(upvoted.arrows[0].pressed).toBe("false");

	votes.pageshow(true);
	expect(upvoted.arrows.map(arrow => arrow.pressed)).toEqual(["true", "false", "true", "false"]);
	expect(upvoted.scores[1].textContent).toBe("11 points");
	expect(switched.arrows.map(arrow => arrow.pressed)).toEqual(["false", "true", "false", "true"]);
	expect(switched.scores[1].textContent).toBe("5 points");
	expect(unchanged.scores[1].textContent).toBeUndefined(); // Already downvoted, so left as rendered.

	votes.pageshow(true); // Applying again changes nothing.
	expect(upvoted.scores[1].textContent).toBe("11 points");
	expect(switched.scores[1].textContent).toBe("5 points");
});

test("the tab remembers its 500 most recent votes", async () => {
	const storage = new Map([["reddont:votes", JSON.stringify(
		Object.fromEntries(Array.from({ length: 500 }, (_, i) => [`t3_old${i}`, "1"])),
	)]]);
	const fresh = voteDom("t3_new");
	const old = voteDom("t3_old1");
	const votes = loadVotes({ dom: [fresh, old], storage, fetch: () => new Response(null, { status: 204 }) });
	await votes.press(fresh.arrows[1]); // A new vote pushes out the oldest.
	let ids = Object.keys(votes.remembered());
	expect(ids).toHaveLength(500);
	expect([ids[0], ids.at(-1)]).toEqual(["t3_old1", "t3_new"]);

	await votes.press(old.arrows[0]); // Voting again on the oldest keeps it, as the newest.
	ids = Object.keys(votes.remembered());
	expect(ids).toHaveLength(500);
	expect([ids[0], ids.at(-1)]).toEqual(["t3_old2", "t3_old1"]);
	expect(votes.remembered().t3_new).toBe("-1");

	storage.set("reddont:votes", "not json");
	await votes.press(fresh.arrows[3]); // Remove the downvote; unreadable storage starts over.
	expect(votes.remembered()).toEqual({ t3_new: "0" });
});
