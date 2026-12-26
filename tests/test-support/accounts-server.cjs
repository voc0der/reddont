// Isolated fixture for account, session, and settings route checks. None of
// these pages should contact Reddit.
const fs = require("node:fs");
const path = require("node:path");
const dataDir = process.env.REDDONT_DATA_DIR;
if (!dataDir || !fs.existsSync(path.join(dataDir, ".accounts-test")) || fs.existsSync(path.join(dataDir, "reddont.db"))) {
	throw new Error("Account tests require a marked, empty temporary data directory");
}

globalThis.fetch = async (input) => {
	throw new Error(`Unexpected upstream request: ${input}`);
};
// Tests connect over localhost, which header sign-in always trusts. An
// X-Test-Peer header stands in for a request from another address
// (src/test_hooks.rs).
require("../index");
