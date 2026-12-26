// The database as reddont creates it, for fixtures to fill.
const { Database } = require("bun:sqlite");
const path = require("node:path");
const { call } = require("./bridge");

const db = new Database(path.join(call("db.open"), "reddont.db"));

module.exports = { db };
