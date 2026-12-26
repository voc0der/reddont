// Loaded before every test file in a coverage run, in the copy of the project
// that run.mjs makes. Bun's test runner ends without the normal exit handlers,
// so each file's counts are written when its tests are done.
const { afterAll } = require("bun:test");
const { randomUUID } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { saveCoverage } = require(path.resolve("tests/bridge"));

afterAll(() => {
	saveCoverage();
	const browser = globalThis.__coverage__;
	if (browser) fs.writeFileSync(path.join(process.env.BROWSER_COVERAGE_DIR, `${randomUUID()}.json`), JSON.stringify(browser));
});
