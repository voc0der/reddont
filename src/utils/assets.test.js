const { afterAll, describe, expect, test } = require("bun:test");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { createAssets } = require("./assets");

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-assets-"));
const vendor = path.join(dir, "vendor-files");
fs.mkdirSync(vendor);
fs.writeFileSync(path.join(dir, "site.css"), "body {}");
fs.writeFileSync(path.join(vendor, "player.js"), "play()");
afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

// The Cache-Control a request with this query gets for a file.
function cacheControl(assets, file, query) {
	let value;
	assets.setHeaders({ req: { query }, set: (_name, set) => { value = set; } }, path.join(dir, file));
	return value;
}

describe("asset addresses", () => {
	const assets = createAssets([["/vendor/", vendor], ["/", dir]]);

	test("carry a version that changes with the file's contents only", () => {
		const first = assets.assetUrl("/site.css");
		expect(first).toMatch(/^\/site\.css\?v=[0-9a-f]{12}$/);
		expect(assets.assetUrl("/site.css")).toBe(first);
		expect(assets.assetUrl("/vendor/player.js")).toMatch(/^\/vendor\/player\.js\?v=[0-9a-f]{12}$/);

		fs.writeFileSync(path.join(dir, "site.css"), "body { color: red }");
		const second = assets.assetUrl("/site.css");
		expect(second).not.toBe(first);

		// A new copy of the same file, as in a rebuilt image, keeps its address.
		fs.utimesSync(path.join(dir, "site.css"), new Date(0), new Date(0));
		expect(assets.assetUrl("/site.css")).toBe(second);
	});

	test("stay as they are for a file that isn't there", () => {
		expect(assets.assetUrl("/no-such-theme.css")).toBe("/no-such-theme.css");
	});

	test("let browsers keep only the current version", () => {
		const { searchParams } = new URL(assets.assetUrl("/site.css"), "http://reddont.test");
		expect(cacheControl(assets, "site.css", { v: searchParams.get("v") })).toBe("public, max-age=31536000, immutable");
		for (const query of [{}, { v: "0123456789ab" }, { v: [searchParams.get("v")] }]) {
			expect(cacheControl(assets, "site.css", query)).toBeUndefined();
		}
	});
});
