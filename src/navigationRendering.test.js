const { describe, expect, test } = require("bun:test");
const pug = require("pug");

const user = { username: "reader", themePreference: "dark" };

function renderFeed(subscriptions, extra = {}) {
	return pug.renderFile("src/views/index.pug", {
		cache: true,
		subreddit: "NightSky",
		posts: { after: null, posts: [] },
		about: null,
		recentOnly: false,
		query: { sort: "hot", view: "card" },
		isMulti: false,
		user,
		isSubbed: true,
		subscribedSubs: [],
		currentUrl: "/r/NightSky",
		navSubscriptions: () => subscriptions,
		...extra,
	});
}

function renderSubs(subscriptions) {
	return pug.renderFile("src/views/subs.pug", {
		cache: true,
		user,
		query: {},
		subs: subscriptions.map((subreddit) => ({ subreddit })),
		navSubscriptions: () => subscriptions,
	});
}

// The phone drawer's panel, from the page's markup.
function drawer(html) {
	const start = html.indexOf('<nav class="m-drawer-panel"');
	expect(start).toBeGreaterThan(-1);
	return html.slice(start, html.indexOf("</nav>", start) + "</nav>".length);
}

function drawerSubs(html) {
	return [...drawer(html).matchAll(/class="m-drawer-item m-drawer-sub" href="([^"]+)"/g)].map(([, href]) => href);
}

describe("phone drawer", () => {
	test("list each subscription under the feeds, with Edit opening the subscriptions page", () => {
		const panel = drawer(renderFeed(["CozyCorners", "NightSky", "TrailNotes"]));

		expect(panel).toContain('<a class="m-drawer-item" href="/?view=card">');
		expect(panel).toContain('<a class="m-drawer-item" href="/r/popular?view=card">');
		expect(panel).toContain('<a class="m-drawer-item" href="/r/all?view=card">');
		expect(panel).toContain('<h2 class="m-drawer-heading" id="m-drawer-subs-title">Subscriptions</h2>');
		expect(panel).toContain('<a class="m-drawer-edit" href="/subs?view=card" aria-label="Edit subscriptions">Edit</a>');
		expect(drawerSubs(renderFeed(["CozyCorners", "NightSky", "TrailNotes"]))).toEqual([
			"/r/CozyCorners?view=card",
			"/r/NightSky?view=card",
			"/r/TrailNotes?view=card",
		]);
		expect(panel).toMatch(/<span class="m-sub-avatar m-only" aria-hidden="true" style="background-color:#[0-9a-f]{6}">T<\/span><span class="m-drawer-sub-name">r\/TrailNotes<\/span>/);
	});

	test("leave search and the account links to the header", () => {
		const panel = drawer(renderFeed(["NightSky"], { user: { ...user, enableSaving: 1 } }));

		for (const route of ["/search", "/dashboard", "/saved", "/logout"]) {
			expect(panel).not.toContain(`href="${route}`);
		}
	});

	test("mark the page being read", () => {
		const community = drawer(renderFeed(["CozyCorners", "NightSky"]));
		expect(community).toContain('href="/r/NightSky?view=card" data-sub="nightsky" aria-current="page"');
		expect(community.match(/aria-current/g)).toHaveLength(1);

		const home = drawer(renderFeed(["NightSky"], { subreddit: "NightSky", isMulti: true, isHomePage: true }));
		expect(home).toContain('<a class="m-drawer-item" href="/?view=card" aria-current="page">');
		expect(home.match(/aria-current/g)).toHaveLength(1);
	});

	test("give each community its own color, the same on every page", () => {
		const colors = (html) => Object.fromEntries(
			[...drawer(html).matchAll(/data-sub="([^"]+)"[^>]*><span class="m-sub-avatar m-only" aria-hidden="true" style="background-color:(#[0-9a-f]{6})"/g)].map(([, sub, color]) => [sub, color]),
		);
		const names = ["CozyCorners", "NightSky", "SelfHosted", "SlowSunday", "SmallProjects", "TrailNotes"];
		const feed = colors(renderFeed(names));

		expect(colors(renderFeed(["TrailNotes", "Other", "NightSky"]))).toMatchObject({ nightsky: feed.nightsky, trailnotes: feed.trailnotes });
		expect(colors(renderFeed(["nightsky"])).nightsky).toBe(feed.nightsky);
		// Not one color for everything, as Reddit's fallback would give.
		expect(new Set(Object.values(feed)).size).toBeGreaterThan(2);
	});

	test("keep Recent and the filter for a list longer than a screen", () => {
		const ten = Array.from({ length: 10 }, (_, index) => `sub${index}`);
		const short = drawer(renderFeed(ten));
		expect(short).not.toContain("m-drawer-recent");
		expect(short).not.toContain("m-drawer-filter");

		const long = drawer(renderFeed([...ten, "sub10"]));
		// Both wait, hidden, for the script that fills Recent and wires the filter.
		expect(long).toContain('<section class="m-drawer-section m-drawer-recent" hidden="hidden" aria-labelledby="m-drawer-recent-title">');
		expect(long).toMatch(/<input class="m-drawer-filter" type="search" placeholder="Filter subscriptions"[^>]* hidden="hidden"\/?>/);
		expect(long.indexOf("m-drawer-recent")).toBeLessThan(long.indexOf("m-drawer-subs"));
	});

	test("point to community search when there are no subscriptions", () => {
		const panel = drawer(renderFeed([]));

		expect(panel).toContain('<p class="m-drawer-empty">No subscriptions yet.</p>');
		expect(panel).toContain('<a class="m-drawer-item" href="/sub-search?view=card">');
	});
});

describe("subscriptions page", () => {
	test("give each row a Joined toggle on a phone, keeping desktop's unsubscribe", () => {
		const html = renderSubs(["NightSky", "TrailNotes"]);

		expect(html).toContain('<button class="add-bulk-btn" type="button" onclick="toggleBulkAdd()" aria-controls="bulk-add-container" aria-expanded="false">Bulk add</button>');
		expect(html).toContain('<button class="m-join m-join-sm is-joined" type="button" data-join-sub="NightSky" data-joined="1" onclick="toggleJoin(this)">Joined</button>');
		expect(html).toContain(`<div class="d-only" id="button-container"><button onclick="toggleSub('TrailNotes')" id="thinger_TrailNotes">unsubscribe</button></div>`);
	});

	test("put Unsubscribe All after the list, away from the filter", () => {
		const html = renderSubs(["NightSky"]);
		const filter = html.indexOf('id="subs-filter"');
		const lastRow = html.indexOf('data-subreddit="NightSky"');
		const removeAll = html.indexOf('<div class="subs-danger"><button class="danger-btn" type="button" onclick="confirmUnsubscribeAll()">Unsubscribe All</button></div>');

		expect(filter).toBeGreaterThan(-1);
		expect(lastRow).toBeGreaterThan(filter);
		expect(removeAll).toBeGreaterThan(lastRow);
		expect(renderSubs([])).not.toContain('class="subs-danger"');
	});
});
