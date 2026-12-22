// Compiles the pages readers open first into Pug's cache, where Express looks
// for them when "view cache" is on. The feed alone takes a few tenths of a
// second, so waiting requests get a turn between templates; other pages compile
// when they're first opened.
const path = require("node:path");
const pug = require("pug");
const logger = require("../logger");

const FIRST_PAGES = ["index.pug", "comments.pug", "posts-partial.pug"];

async function warmTemplates(dir) {
	for (const name of FIRST_PAGES) {
		await new Promise((resolve) => setTimeout(resolve, 0));
		try {
			pug.compileFile(path.join(dir, name), { cache: true });
		} catch (err) {
			// The page that uses it reports the error to its reader too.
			logger.error(`Template ${name} doesn't compile`, err);
		}
	}
}

module.exports = { warmTemplates };
