const { expect, test } = require("bun:test");
const fs = require("node:fs");
const path = require("node:path");

// reddont ships its own copy of dash.js. An update to the dashjs package fails
// here until the copies in src/vendor are replaced with the new files.
test.each([
	["dash.all.min.js", "dist/modern/umd/dash.all.min.js"],
	["dash.all.min.js.LICENSE.txt", "dist/modern/umd/dash.all.min.js.LICENSE.txt"],
	["dash.LICENSE.md", "LICENSE.md"],
])("src/vendor/%s is the installed dashjs package's %s", (copy, original) => {
	const read = (...parts) => fs.readFileSync(path.join(__dirname, "..", ...parts), "utf8");
	expect(read("src/vendor", copy) === read("node_modules/dashjs", original)).toBe(true);
});
