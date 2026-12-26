const { describe, expect, test } = require("bun:test");
const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const toolEnv = require("./test-support/tool-env.cjs");

// Opens the database in a separate process with only the given environment.
// `volume` stands in for a container's /data; without one, there's no /data.
function openDatabase(env, volume) {
	const result = spawnSync(process.execPath, [
		"run",
		"--no-env-file",
		"--preload",
		path.join(__dirname, "test-support", volume ? "data-volume.cjs" : "no-data-volume.cjs"),
		path.join(__dirname, "db.js"),
	], { env: { ...toolEnv, ...(volume && { TEST_DATA_VOLUME: volume }), ...env }, encoding: "utf8" });
	expect(result.stderr).toBe("");
	expect(result.status).toBe(0);
}

describe("data directory", () => {
	test("uses REDDONT_DATA_DIR, then XDG_DATA_HOME, then ~/.local/share outside a container", () => {
		const root = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-data-dir-"));
		const database = (...parts) => fs.existsSync(path.join(root, ...parts, "reddont.db"));
		try {
			openDatabase({ HOME: path.join(root, "home"), XDG_DATA_HOME: path.join(root, "xdg"), REDDONT_DATA_DIR: path.join(root, "explicit") });
			expect(database("explicit")).toBe(true);
			expect(database("xdg", "reddont")).toBe(false);

			openDatabase({ HOME: path.join(root, "home"), XDG_DATA_HOME: path.join(root, "xdg") });
			expect(database("xdg", "reddont")).toBe(true);
			expect(database("home", ".local", "share", "reddont")).toBe(false);

			openDatabase({ HOME: path.join(root, "home") });
			expect(database("home", ".local", "share", "reddont")).toBe(true);
		} finally {
			fs.rmSync(root, { recursive: true, force: true });
		}
	}, 15000);

	test("uses a container's /data volume, unless REDDONT_DATA_DIR names another", () => {
		const root = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-data-dir-"));
		const database = (...parts) => fs.existsSync(path.join(root, ...parts, "reddont.db"));
		const volume = path.join(root, "volume");
		const elsewhere = { HOME: path.join(root, "home"), XDG_DATA_HOME: path.join(root, "xdg") };
		fs.mkdirSync(volume);
		try {
			openDatabase({ ...elsewhere, REDDONT_DATA_DIR: path.join(root, "explicit") }, volume);
			expect(database("explicit")).toBe(true);
			expect(database("volume")).toBe(false);

			openDatabase(elsewhere, volume);
			expect(database("volume")).toBe(true);
			expect(database("xdg", "reddont")).toBe(false);
			expect(database("home", ".local", "share", "reddont")).toBe(false);
		} finally {
			fs.rmSync(root, { recursive: true, force: true });
		}
	}, 15000);
});

test("existing accounts are read-only after upgrading", () => {
	const { Database } = require("bun:sqlite");
	const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-upgrade-"));
	const db = new Database(path.join(dataDir, "reddont.db"));
	try {
		db.run("CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT UNIQUE, password_hash TEXT)");
		db.run("INSERT INTO users (username) VALUES ('existing')");
		openDatabase({ REDDONT_DATA_DIR: dataDir });
		expect(db.query("SELECT readOnly FROM users WHERE username = 'existing'").get().readOnly).toBe(1);
	} finally {
		db.close();
		fs.rmSync(dataDir, { recursive: true, force: true });
	}
});
