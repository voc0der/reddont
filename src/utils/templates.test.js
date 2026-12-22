const { afterAll, expect, spyOn, test } = require("bun:test");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const pug = require("pug");
const logger = require("../logger");
const { warmTemplates } = require("./templates");

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-templates-"));
afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

test("compiles the first pages into the cache Express reads, past one that's broken", async () => {
	for (const name of ["index", "posts-partial"]) fs.writeFileSync(path.join(dir, `${name}.pug`), `p ${name}`);
	fs.writeFileSync(path.join(dir, "comments.pug"), "p(");
	const logged = spyOn(logger, "error").mockImplementation(() => {});
	try {
		await warmTemplates(dir);
		expect(logged.mock.calls.map(([message]) => message)).toEqual(["Template comments.pug doesn't compile"]);
	} finally {
		logged.mockRestore();
	}

	// Rendering as Express does uses the compiled copy, not the file.
	for (const name of ["index", "posts-partial"]) {
		const file = path.join(dir, `${name}.pug`);
		fs.writeFileSync(file, "p changed");
		expect(pug.renderFile(file, { cache: true })).toBe(`<p>${name}</p>`);
	}
});
