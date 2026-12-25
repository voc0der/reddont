// Preloaded before db.js in the data directory test. Stands the directory in
// TEST_DATA_VOLUME in for a container's /data volume, so the test can never
// open a real installation's database.
const fs = require("node:fs");
const path = require("node:path");
const sqlite = require("bun:sqlite");

const volume = process.env.TEST_DATA_VOLUME;
if (!volume) throw new Error("The data volume test requires TEST_DATA_VOLUME");
const onVolume = (target) => (/^\/data(\/|$)/.test(target) ? path.join(volume, target.slice("/data".length)) : target);

for (const name of ["existsSync", "mkdirSync"]) {
	const original = fs[name];
	fs[name] = (target, ...args) => original(onVolume(target), ...args);
}
const { Database } = sqlite;
sqlite.Database = class extends Database {
	constructor(file, options) {
		super(onVolume(file), options);
	}
};
if (require("bun:sqlite").Database === Database) throw new Error("The database could not be moved off /data");
