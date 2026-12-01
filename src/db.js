const { Database } = require("bun:sqlite");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

function getDefaultDataDir() {
	if (fs.existsSync("/data")) {
		return "/data";
	}

	const xdgDataHome = process.env.XDG_DATA_HOME;
	if (xdgDataHome) {
		return path.join(xdgDataHome, "reddont");
	}

	return path.join(os.homedir(), ".local", "share", "reddont");
}

const dataDir = process.env.REDDONT_DATA_DIR || getDefaultDataDir();
fs.mkdirSync(dataDir, { recursive: true });
const dbPath = path.join(dataDir, "reddont.db");
const db = new Database(dbPath, {
	strict: true,
});

function runMigration(name, migrationFn) {
	const exists = db
		.query("SELECT * FROM migrations WHERE name = $name")
		.get({ name });

	if (!exists) {
		migrationFn();
		db.query("INSERT INTO migrations (name) VALUES ($name)").run({ name });
	}
}

// users table
db.run(`
  CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT UNIQUE,
    password_hash TEXT
  )
`);

// subs table
db.run(`
  CREATE TABLE IF NOT EXISTS subscriptions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER,
    subreddit TEXT,
    FOREIGN KEY(user_id) REFERENCES users(id),
    UNIQUE(user_id, subreddit)
  )
`);

db.run(`
  CREATE TABLE IF NOT EXISTS invites (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    token TEXT NOT NULL,
    createdAt TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
    usedAt TIMESTAMP
  )
`);

// migrations table
db.query(`
  CREATE TABLE IF NOT EXISTS migrations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT UNIQUE
  )
`).run();

runMigration("add-isAdmin-column", () => {
	db.query(`
    ALTER TABLE users
    ADD COLUMN isAdmin INTEGER DEFAULT 0
  `).run();

	// first user is admin
	db.query(`
    UPDATE users
    SET isAdmin = 1
    WHERE id = (SELECT MIN(id) FROM users)
  `).run();
});

runMigration("add-infinite-scroll-column", () => {
	db.query(`
    ALTER TABLE users
    ADD COLUMN infiniteScroll INTEGER DEFAULT 0
  `).run();
});

runMigration("add-theme-preference-column", () => {
	db.query(`
    ALTER TABLE users
    ADD COLUMN themePreference TEXT DEFAULT 'auto'
  `).run();
});

runMigration("add-classic-layout-column", () => {
	db.query(`
    ALTER TABLE users
    ADD COLUMN useClassicLayout INTEGER DEFAULT 0
  `).run();
});

runMigration("add-high-res-thumbnails-column", () => {
	db.query(`
    ALTER TABLE users
    ADD COLUMN highResThumbnails INTEGER DEFAULT 1
  `).run();
});

runMigration("add-show-nsfw-thumbnails-column", () => {
	db.query(`
    ALTER TABLE users
    ADD COLUMN showNsfwThumbnails INTEGER DEFAULT 0
  `).run();
});

runMigration("add-reddit-auth-headers-column", () => {
	db.query(`
    ALTER TABLE users
    ADD COLUMN redditAuthHeaders TEXT
  `).run();
});

runMigration("add-share-reddit-cookie-column", () => {
	db.query(`
    ALTER TABLE users
    ADD COLUMN shareRedditCookie INTEGER NOT NULL DEFAULT 0
  `).run();
});

// A Reddit OAuth app (src/redditOAuth.js) beside the saved cookie or token:
// which of the two goes first, and whether the app is shared like the cookie.
runMigration("add-reddit-oauth-columns", () => {
	db.transaction(() => {
		db.query("ALTER TABLE users ADD COLUMN redditOAuthAppId TEXT").run();
		db.query("ALTER TABLE users ADD COLUMN shareRedditOAuth INTEGER NOT NULL DEFAULT 0").run();
		db.query("ALTER TABLE users ADD COLUMN redditAuthPrimary TEXT NOT NULL DEFAULT 'cookie'").run();
	})();
});

// Saved posts and comments (issue #87) belong to the reddont account, not
// to Reddit, and are off until the user turns saving on. Each is kept by
// its fullname: t3_ for a post, t1_ for a comment. Saving again after
// unsaving adds a new row, so the newest id is the most recent save.
runMigration("add-saved-things", () => {
	db.transaction(() => {
		db.query("ALTER TABLE users ADD COLUMN enableSaving INTEGER NOT NULL DEFAULT 0").run();
		db.query(`
      CREATE TABLE saved_things (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        user_id INTEGER NOT NULL,
        fullname TEXT NOT NULL,
        saved_at INTEGER NOT NULL,
        FOREIGN KEY(user_id) REFERENCES users(id),
        UNIQUE(user_id, fullname)
      )
    `).run();
	})();
});

runMigration("add-oidc-support", () => {
	// Core OIDC fields
	db.query(`
    ALTER TABLE users
    ADD COLUMN oidc_sub TEXT
  `).run();
	db.query(`
    ALTER TABLE users
    ADD COLUMN oidc_refresh_token TEXT
  `).run();
	db.query(`
    ALTER TABLE users
    ADD COLUMN oidc_token_expires_at INTEGER
  `).run();

	// Optional: store groups from OIDC / remote headers (JSON array string)
	db.query(`
    ALTER TABLE users
    ADD COLUMN groups TEXT DEFAULT '[]'
  `).run();

	// Indexes (SQLite UNIQUE index allows multiple NULLs)
	db.query(`
    CREATE UNIQUE INDEX IF NOT EXISTS idx_users_oidc_sub_unique ON users(oidc_sub)
  `).run();
	db.query(`
    CREATE INDEX IF NOT EXISTS idx_users_oidc_sub ON users(oidc_sub)
  `).run();
});

runMigration("add-api-key-column", () => {
	db.query(`
    ALTER TABLE users
    ADD COLUMN apiKey TEXT
  `).run();

	// SQLite UNIQUE indexes allow multiple NULLs, so users without a key are fine
	db.query(`
    CREATE UNIQUE INDEX IF NOT EXISTS idx_users_api_key_unique ON users(apiKey)
  `).run();
});

// Reddit folds some comments, such as those with a "comment score below
// threshold", by sending collapsed: true. reddont folds them too unless the
// user turns this off.
runMigration("add-follow-reddit-collapse-column", () => {
	db.query(`
    ALTER TABLE users
    ADD COLUMN followRedditCollapse INTEGER NOT NULL DEFAULT 1
  `).run();
});

// Who created each invite: besides admins, only they can delete it. Older
// invites have no creator, so only admins can.
runMigration("add-invite-created-by-column", () => {
	db.query(`
    ALTER TABLE invites
    ADD COLUMN createdBy INTEGER
  `).run();
});

runMigration("add-read-only-column", () => {
	db.query("ALTER TABLE users ADD COLUMN readOnly INTEGER NOT NULL DEFAULT 1").run();
});

module.exports = { db, dataDir };
