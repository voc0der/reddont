//! reddont's SQLite database: accounts, subscriptions, invites and saves.
use crate::env;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub type Result<T> = rusqlite::Result<T>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct User {
    pub id: i64,
    pub username: String,
    /// Missing for an account that can't sign in with a password.
    pub password_hash: Option<String>,
    pub is_admin: bool,
    pub infinite_scroll: bool,
    pub theme_preference: Option<String>,
    pub use_classic_layout: bool,
    pub high_res_thumbnails: bool,
    pub show_nsfw_thumbnails: bool,
    pub enable_saving: bool,
    pub follow_reddit_collapse: bool,
    /// Whether the account may only read Reddit.
    pub read_only: bool,
    pub reddit_auth_headers: Option<String>,
    pub share_reddit_cookie: bool,
    pub reddit_oauth_app_id: Option<String>,
    pub share_reddit_oauth: bool,
    pub reddit_auth_primary: Option<String>,
    pub oidc_sub: Option<String>,
    pub oidc_refresh_token: Option<String>,
    pub oidc_token_expires_at: Option<i64>,
    pub groups: Option<String>,
    pub api_key: Option<String>,
}

fn text(row: &Row, column: &str) -> Result<Option<String>> {
    Ok(row.get::<_, Option<String>>(column)?.filter(|text| !text.is_empty()))
}

fn on(row: &Row, column: &str) -> Result<bool> {
    Ok(row.get::<_, Option<i64>>(column)? == Some(1))
}

impl User {
    fn from_row(row: &Row) -> Result<User> {
        Ok(User {
            id: row.get("id")?,
            username: row.get::<_, Option<String>>("username")?.unwrap_or_default(),
            password_hash: text(row, "password_hash")?,
            is_admin: on(row, "isAdmin")?,
            infinite_scroll: on(row, "infiniteScroll")?,
            theme_preference: text(row, "themePreference")?,
            use_classic_layout: on(row, "useClassicLayout")?,
            high_res_thumbnails: on(row, "highResThumbnails")?,
            show_nsfw_thumbnails: on(row, "showNsfwThumbnails")?,
            enable_saving: on(row, "enableSaving")?,
            follow_reddit_collapse: on(row, "followRedditCollapse")?,
            read_only: row.get::<_, Option<i64>>("readOnly")? != Some(0),
            reddit_auth_headers: text(row, "redditAuthHeaders")?,
            share_reddit_cookie: on(row, "shareRedditCookie")?,
            reddit_oauth_app_id: text(row, "redditOAuthAppId")?,
            share_reddit_oauth: on(row, "shareRedditOAuth")?,
            reddit_auth_primary: text(row, "redditAuthPrimary")?,
            oidc_sub: text(row, "oidc_sub")?,
            oidc_refresh_token: text(row, "oidc_refresh_token")?,
            oidc_token_expires_at: row.get("oidc_token_expires_at")?,
            groups: text(row, "groups")?,
            api_key: text(row, "apiKey")?,
        })
    }
}

/// An account as the user pages show it.
#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub id: i64,
    pub username: String,
    pub is_admin: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Invite {
    pub id: i64,
    pub token: String,
    pub created_at: Option<String>,
    pub used_at: Option<String>,
    pub created_by: Option<i64>,
}

impl Invite {
    fn from_row(row: &Row) -> Result<Invite> {
        Ok(Invite {
            id: row.get("id")?,
            token: row.get("token")?,
            created_at: text(row, "createdAt")?,
            used_at: text(row, "usedAt")?,
            created_by: row.get("createdBy")?,
        })
    }
}

/// What the preferences form saves. `None` keeps the stored value.
#[derive(Debug)]
pub struct Preferences {
    pub infinite_scroll: bool,
    pub use_classic_layout: bool,
    pub theme_preference: String,
    pub high_res_thumbnails: bool,
    pub show_nsfw_thumbnails: bool,
    pub enable_saving: bool,
    pub follow_reddit_collapse: bool,
    pub read_only: Option<bool>,
    pub share_reddit_cookie: bool,
    pub share_reddit_oauth: bool,
    pub reddit_auth_primary: &'static str,
    pub reddit_auth_headers: Option<Option<String>>,
    pub reddit_oauth_app_id: Option<Option<String>>,
}

/// An account to create.
#[derive(Default)]
pub struct NewUser<'a> {
    pub username: &'a str,
    pub password_hash: &'a str,
    pub is_admin: bool,
    pub groups: &'a str,
    pub oidc_sub: Option<&'a str>,
    pub oidc_refresh_token: Option<&'a str>,
    pub oidc_token_expires_at: Option<i64>,
}

pub struct Db {
    connection: Mutex<Connection>,
    pub data_dir: PathBuf,
}

/// Where the database lives without REDDONT_DATA_DIR.
fn default_data_dir() -> PathBuf {
    let volume = PathBuf::from("/data");
    #[cfg(feature = "test-hooks")]
    let volume = crate::test_hooks::data_volume().unwrap_or(volume);
    if volume.exists() {
        return volume;
    }
    if let Some(data_home) = env::non_empty("XDG_DATA_HOME") {
        return Path::new(&data_home).join("reddont");
    }
    let home = env::non_empty("HOME").unwrap_or_else(|| "/root".into());
    Path::new(&home).join(".local/share/reddont")
}

const TABLES: &str = "
CREATE TABLE IF NOT EXISTS users (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  username TEXT UNIQUE,
  password_hash TEXT
);
CREATE TABLE IF NOT EXISTS subscriptions (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id INTEGER,
  subreddit TEXT,
  FOREIGN KEY(user_id) REFERENCES users(id),
  UNIQUE(user_id, subreddit)
);
CREATE TABLE IF NOT EXISTS invites (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  token TEXT NOT NULL,
  createdAt TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
  usedAt TIMESTAMP
);
CREATE TABLE IF NOT EXISTS migrations (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT UNIQUE
);
";

/// Changes to the schema, each made once and recorded by its name, so a
/// database from any earlier release opens.
const MIGRATIONS: [(&str, &str); 15] = [
    (
        // The first user is an admin.
        "add-isAdmin-column",
        "ALTER TABLE users ADD COLUMN isAdmin INTEGER DEFAULT 0;
         UPDATE users SET isAdmin = 1 WHERE id = (SELECT MIN(id) FROM users);",
    ),
    ("add-infinite-scroll-column", "ALTER TABLE users ADD COLUMN infiniteScroll INTEGER DEFAULT 0;"),
    ("add-theme-preference-column", "ALTER TABLE users ADD COLUMN themePreference TEXT DEFAULT 'auto';"),
    ("add-classic-layout-column", "ALTER TABLE users ADD COLUMN useClassicLayout INTEGER DEFAULT 0;"),
    ("add-high-res-thumbnails-column", "ALTER TABLE users ADD COLUMN highResThumbnails INTEGER DEFAULT 1;"),
    ("add-show-nsfw-thumbnails-column", "ALTER TABLE users ADD COLUMN showNsfwThumbnails INTEGER DEFAULT 0;"),
    ("add-reddit-auth-headers-column", "ALTER TABLE users ADD COLUMN redditAuthHeaders TEXT;"),
    ("add-share-reddit-cookie-column", "ALTER TABLE users ADD COLUMN shareRedditCookie INTEGER NOT NULL DEFAULT 0;"),
    (
        // A Reddit OAuth app beside the saved cookie or token: which of the two
        // goes first, and whether the app is shared like the cookie.
        "add-reddit-oauth-columns",
        "ALTER TABLE users ADD COLUMN redditOAuthAppId TEXT;
         ALTER TABLE users ADD COLUMN shareRedditOAuth INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE users ADD COLUMN redditAuthPrimary TEXT NOT NULL DEFAULT 'cookie';",
    ),
    (
        // Saved posts and comments (issue #87) belong to the reddont account,
        // not to Reddit, and are off until the user turns saving on. Each is
        // kept by its fullname: t3_ for a post, t1_ for a comment. Saving again
        // after unsaving adds a new row, so the newest id is the most recent
        // save.
        "add-saved-things",
        "ALTER TABLE users ADD COLUMN enableSaving INTEGER NOT NULL DEFAULT 0;
         CREATE TABLE saved_things (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           user_id INTEGER NOT NULL,
           fullname TEXT NOT NULL,
           saved_at INTEGER NOT NULL,
           FOREIGN KEY(user_id) REFERENCES users(id),
           UNIQUE(user_id, fullname)
         );",
    ),
    (
        // Groups come from OIDC or remote headers, as a JSON array.
        "add-oidc-support",
        "ALTER TABLE users ADD COLUMN oidc_sub TEXT;
         ALTER TABLE users ADD COLUMN oidc_refresh_token TEXT;
         ALTER TABLE users ADD COLUMN oidc_token_expires_at INTEGER;
         ALTER TABLE users ADD COLUMN groups TEXT DEFAULT '[]';
         CREATE UNIQUE INDEX IF NOT EXISTS idx_users_oidc_sub_unique ON users(oidc_sub);
         CREATE INDEX IF NOT EXISTS idx_users_oidc_sub ON users(oidc_sub);",
    ),
    (
        "add-api-key-column",
        "ALTER TABLE users ADD COLUMN apiKey TEXT;
         CREATE UNIQUE INDEX IF NOT EXISTS idx_users_api_key_unique ON users(apiKey);",
    ),
    (
        // Reddit folds some comments, such as those with a "comment score below
        // threshold", by sending collapsed: true. reddont folds them too unless
        // the user turns this off.
        "add-follow-reddit-collapse-column",
        "ALTER TABLE users ADD COLUMN followRedditCollapse INTEGER NOT NULL DEFAULT 1;",
    ),
    (
        // Who created each invite: besides admins, only they can delete it.
        // Older invites have no creator, so only admins can.
        "add-invite-created-by-column",
        "ALTER TABLE invites ADD COLUMN createdBy INTEGER;",
    ),
    ("add-read-only-column", "ALTER TABLE users ADD COLUMN readOnly INTEGER NOT NULL DEFAULT 1;"),
];

fn migrate(connection: &mut Connection) -> Result<()> {
    connection.execute_batch(TABLES)?;
    for (name, sql) in MIGRATIONS {
        let done =
            connection.query_row("SELECT 1 FROM migrations WHERE name = ?", [name], |_| Ok(())).optional()?.is_some();
        if !done {
            let change = connection.transaction()?;
            change.execute_batch(sql)?;
            change.execute("INSERT INTO migrations (name) VALUES (?)", [name])?;
            change.commit()?;
        }
    }
    Ok(())
}

impl Db {
    pub fn open() -> std::result::Result<Db, Box<dyn std::error::Error + Send + Sync>> {
        Self::open_in(env::non_empty("REDDONT_DATA_DIR").map_or_else(default_data_dir, PathBuf::from))
    }

    pub fn open_in(data_dir: PathBuf) -> std::result::Result<Db, Box<dyn std::error::Error + Send + Sync>> {
        std::fs::create_dir_all(&data_dir)?;
        let mut connection = Connection::open(data_dir.join("reddont.db"))?;
        // A locked database fails at once rather than holding up every request.
        connection.busy_timeout(Duration::ZERO)?;
        // reddont deletes an account's rows itself, and never enforced the
        // foreign keys, so an older database may hold rows that break them.
        connection.pragma_update(None, "foreign_keys", false)?;
        migrate(&mut connection)?;
        Ok(Db { connection: Mutex::new(connection), data_dir })
    }

    /// The connection, for one short query or transaction at a time.
    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.connection.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn user_where(&self, condition: &str, value: impl rusqlite::ToSql) -> Result<Option<User>> {
        self.lock()
            .prepare_cached(&format!("SELECT * FROM users WHERE {condition} = ?"))?
            .query_row([value], User::from_row)
            .optional()
    }

    pub fn user(&self, id: i64) -> Result<Option<User>> {
        self.user_where("id", id)
    }

    pub fn user_named(&self, username: &str) -> Result<Option<User>> {
        self.user_where("username", username)
    }

    pub fn user_with_oidc_sub(&self, sub: &str) -> Result<Option<User>> {
        self.user_where("oidc_sub", sub)
    }

    pub fn user_with_api_key(&self, key: &str) -> Result<Option<User>> {
        self.user_where("apiKey", key)
    }

    pub fn has_users(&self) -> Result<bool> {
        Ok(self.lock().query_row("SELECT 1 FROM users LIMIT 1", [], |_| Ok(())).optional()?.is_some())
    }

    /// Adds an account and returns its ID.
    pub fn add_user(&self, user: &NewUser) -> Result<i64> {
        insert_user(&self.lock(), user)
    }

    /// Adds an account and marks the invite used, both or neither. None when
    /// someone else used the invite first.
    pub fn add_invited_user(&self, invite: i64, user: &NewUser) -> Result<Option<i64>> {
        let mut connection = self.lock();
        let change = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let claimed = change
            .execute("UPDATE invites SET usedAt = CURRENT_TIMESTAMP WHERE id = ? AND usedAt IS NULL", [invite])?;
        if claimed == 0 {
            return Ok(None);
        }
        let id = insert_user(&change, user)?;
        change.commit()?;
        Ok(Some(id))
    }

    pub fn set_roles(&self, id: i64, is_admin: bool, groups: &str) -> Result<()> {
        self.lock().execute("UPDATE users SET isAdmin = ?, groups = ? WHERE id = ?", params![is_admin, groups, id])?;
        Ok(())
    }

    /// Links an account to an OIDC identity.
    pub fn link_oidc(
        &self,
        id: i64,
        sub: &str,
        refresh_token: Option<&str>,
        expires_at: Option<i64>,
        is_admin: bool,
        groups: &str,
    ) -> Result<()> {
        self.lock().execute(
            "UPDATE users SET oidc_sub = ?, oidc_refresh_token = ?, oidc_token_expires_at = ?, isAdmin = ?, groups = ? WHERE id = ?",
            params![sub, refresh_token, expires_at, is_admin, groups, id],
        )?;
        Ok(())
    }

    /// Records an OIDC sign-in, keeping the refresh token without a new one.
    pub fn update_oidc(
        &self,
        id: i64,
        refresh_token: Option<&str>,
        expires_at: Option<i64>,
        is_admin: bool,
        groups: &str,
    ) -> Result<()> {
        self.lock().execute(
            "UPDATE users SET isAdmin = ?, groups = ?, oidc_token_expires_at = ?, oidc_refresh_token = COALESCE(?, oidc_refresh_token) WHERE id = ?",
            params![is_admin, groups, expires_at, refresh_token, id],
        )?;
        Ok(())
    }

    pub fn set_oidc_tokens(&self, id: i64, refresh_token: &str, expires_at: Option<i64>) -> Result<()> {
        self.lock().execute(
            "UPDATE users SET oidc_refresh_token = ?, oidc_token_expires_at = ? WHERE id = ?",
            params![refresh_token, expires_at, id],
        )?;
        Ok(())
    }

    pub fn set_api_key(&self, id: i64, key: Option<&str>) -> Result<()> {
        self.lock().execute("UPDATE users SET apiKey = ? WHERE id = ?", params![key, id])?;
        Ok(())
    }

    pub fn set_preferences(&self, id: i64, preferences: &Preferences) -> Result<()> {
        let headers = &preferences.reddit_auth_headers;
        let app_id = &preferences.reddit_oauth_app_id;
        self.lock().execute(
            "UPDATE users SET infiniteScroll = ?, useClassicLayout = ?, themePreference = ?, highResThumbnails = ?,
               showNsfwThumbnails = ?, readOnly = COALESCE(?, readOnly), enableSaving = ?, followRedditCollapse = ?,
               shareRedditCookie = ?, shareRedditOAuth = ?, redditAuthPrimary = ?,
               redditAuthHeaders = CASE WHEN ? THEN ? ELSE redditAuthHeaders END,
               redditOAuthAppId = CASE WHEN ? THEN ? ELSE redditOAuthAppId END
             WHERE id = ?",
            params![
                preferences.infinite_scroll,
                preferences.use_classic_layout,
                preferences.theme_preference,
                preferences.high_res_thumbnails,
                preferences.show_nsfw_thumbnails,
                preferences.read_only,
                preferences.enable_saving,
                preferences.follow_reddit_collapse,
                preferences.share_reddit_cookie,
                preferences.share_reddit_oauth,
                preferences.reddit_auth_primary,
                headers.is_some(),
                headers.as_ref().and_then(Option::as_ref),
                app_id.is_some(),
                app_id.as_ref().and_then(Option::as_ref),
                id
            ],
        )?;
        Ok(())
    }

    /// The accounts whose Reddit cookie or app others may use, oldest first.
    pub fn reddit_sharers(&self) -> Result<Vec<User>> {
        self.lock()
            .prepare_cached(
                "SELECT * FROM users WHERE (shareRedditCookie = 1 AND redditAuthHeaders IS NOT NULL) OR (shareRedditOAuth = 1 AND redditOAuthAppId IS NOT NULL) ORDER BY id",
            )?
            .query_map([], User::from_row)?
            .collect()
    }

    /// The communities a user subscribes to, in the order of the index that
    /// finds them: capital letters first.
    pub fn subscriptions(&self, user_id: i64) -> Result<Vec<String>> {
        self.subscriptions_by("subreddit", user_id)
    }

    /// The same in the order readers see.
    pub fn subscriptions_by_name(&self, user_id: i64) -> Result<Vec<String>> {
        self.subscriptions_by("LOWER(subreddit)", user_id)
    }

    fn subscriptions_by(&self, order: &str, user_id: i64) -> Result<Vec<String>> {
        self.lock()
            .prepare_cached(&format!("SELECT subreddit FROM subscriptions WHERE user_id = ? ORDER BY {order}"))?
            .query_map([user_id], |row| row.get(0))?
            .collect()
    }

    pub fn is_subscribed(&self, user_id: i64, subreddit: &str) -> Result<bool> {
        let subscription = "SELECT 1 FROM subscriptions WHERE user_id = ? AND subreddit = ?";
        self.lock().prepare_cached(subscription)?.exists(params![user_id, subreddit])
    }

    pub fn subscribe(&self, user_id: i64, subreddit: &str) -> Result<()> {
        self.lock()
            .execute("INSERT INTO subscriptions (user_id, subreddit) VALUES (?, ?)", params![user_id, subreddit])?;
        Ok(())
    }

    pub fn unsubscribe(&self, user_id: i64, subreddit: &str) -> Result<()> {
        self.lock()
            .execute("DELETE FROM subscriptions WHERE user_id = ? AND subreddit = ?", params![user_id, subreddit])?;
        Ok(())
    }

    /// Adds and removes subscriptions together, or changes nothing. Returns how
    /// many were added and removed; one already there in other capital letters
    /// isn't added again.
    pub fn change_subscriptions(&self, user_id: i64, add: &[String], remove: &[String]) -> Result<(usize, usize)> {
        let mut connection = self.lock();
        let change = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (mut added, mut removed) = (0, 0);
        for name in remove {
            removed += change
                .prepare_cached("DELETE FROM subscriptions WHERE user_id = ? AND subreddit = ?")?
                .execute(params![user_id, name])?;
        }
        for name in add {
            added += change
                .prepare_cached(
                    "INSERT INTO subscriptions (user_id, subreddit) SELECT ?1, ?2 WHERE NOT EXISTS (SELECT 1 FROM subscriptions WHERE user_id = ?1 AND subreddit = ?2 COLLATE NOCASE)",
                )?
                .execute(params![user_id, name])?;
        }
        change.commit()?;
        Ok((added, removed))
    }

    pub fn unsubscribe_all(&self, user_id: i64) -> Result<usize> {
        self.lock().execute("DELETE FROM subscriptions WHERE user_id = ?", [user_id])
    }

    pub fn save(&self, user_id: i64, name: &str, saved_at: i64) -> Result<()> {
        self.lock().execute(
            "INSERT INTO saved_things (user_id, fullname, saved_at) VALUES (?, ?, ?) ON CONFLICT(user_id, fullname) DO NOTHING",
            params![user_id, name, saved_at],
        )?;
        Ok(())
    }

    pub fn unsave(&self, user_id: i64, name: &str) -> Result<()> {
        self.lock().execute("DELETE FROM saved_things WHERE user_id = ? AND fullname = ?", params![user_id, name])?;
        Ok(())
    }

    pub fn saved_names(&self, user_id: i64) -> Result<Vec<String>> {
        self.lock()
            .prepare_cached("SELECT fullname FROM saved_things WHERE user_id = ?")?
            .query_map([user_id], |row| row.get(0))?
            .collect()
    }

    /// Up to `limit` saves made before the one with the ID `before`, newest
    /// first, each with its ID.
    pub fn saves_before(&self, user_id: i64, before: i64, limit: usize) -> Result<Vec<(i64, String)>> {
        self.lock()
            .prepare_cached(
                "SELECT id, fullname FROM saved_things WHERE user_id = ? AND id < ? ORDER BY id DESC LIMIT ?",
            )?
            .query_map(params![user_id, before, limit as i64], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Every invite, or those one user created.
    pub fn invites(&self, created_by: Option<i64>) -> Result<Vec<Invite>> {
        self.lock()
            .prepare_cached("SELECT * FROM invites WHERE ?1 IS NULL OR createdBy = ?1 ORDER BY id")?
            .query_map([created_by], Invite::from_row)?
            .collect()
    }

    fn invite_where(&self, condition: &str, value: &str) -> Result<Option<Invite>> {
        self.lock()
            .prepare_cached(&format!("SELECT * FROM invites WHERE {condition} = ?"))?
            .query_row([value], Invite::from_row)
            .optional()
    }

    pub fn invite(&self, id: &str) -> Result<Option<Invite>> {
        self.invite_where("id", id)
    }

    pub fn invite_with_token(&self, token: &str) -> Result<Option<Invite>> {
        self.invite_where("token", token)
    }

    pub fn add_invite(&self, token: &str, created_by: i64) -> Result<()> {
        self.lock().execute("INSERT INTO invites (token, createdBy) VALUES (?, ?)", params![token, created_by])?;
        Ok(())
    }

    pub fn delete_invite(&self, id: i64) -> Result<()> {
        self.lock().execute("DELETE FROM invites WHERE id = ?", [id])?;
        Ok(())
    }

    pub fn is_admin(&self, id: i64) -> Result<bool> {
        Ok(find_account(&self.lock(), id)?.is_some_and(|account| account.is_admin))
    }

    pub fn account(&self, id: i64) -> Result<Option<Account>> {
        find_account(&self.lock(), id)
    }

    pub fn accounts(&self) -> Result<Vec<Account>> {
        self.lock()
            .prepare_cached("SELECT id, username, isAdmin FROM users ORDER BY username COLLATE NOCASE, id")?
            .query_map([], read_account)?
            .collect()
    }

    /// Changes an account, or says with a status and message why not. Access
    /// and the last administrator are checked inside the write transaction, as
    /// hashing a password has let other requests run since the page's check.
    pub fn update_account(
        &self,
        admin: i64,
        id: i64,
        username: &str,
        is_admin: bool,
        password_hash: Option<&str>,
    ) -> Result<std::result::Result<(), Refusal>> {
        let mut connection = self.lock();
        let change = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !find_account(&change, admin)?.is_some_and(|admin| admin.is_admin) {
            return Ok(Err((403, "Only admins can access this route.")));
        }
        let Some(current) = find_account(&change, id)? else { return Ok(Err((404, "User not found."))) };
        if !is_admin && is_last_admin(&change, &current)? {
            return Ok(Err((409, "Keep at least one administrator.")));
        }
        let same_name = "SELECT 1 FROM users WHERE username = ? AND id != ?";
        if change.prepare_cached(same_name)?.exists(params![username, id])? {
            return Ok(Err((409, "That username is already in use.")));
        }
        change.execute(
            "UPDATE users SET username = ?, isAdmin = ?, password_hash = COALESCE(?, password_hash) WHERE id = ?",
            params![username, is_admin, password_hash, id],
        )?;
        change.commit()?;
        Ok(Ok(()))
    }

    /// Deletes an account and everything it keeps, or says why not.
    pub fn delete_account(&self, admin: i64, id: Option<i64>) -> Result<std::result::Result<(), Refusal>> {
        let mut connection = self.lock();
        let change = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Authentication can await an SSO refresh while another admin revokes access.
        if !find_account(&change, admin)?.is_some_and(|admin| admin.is_admin) {
            return Ok(Err((403, "Only admins can access this route.")));
        }
        let Some(account) = id.map(|id| find_account(&change, id)).transpose()?.flatten() else {
            return Ok(Err((404, "User not found.")));
        };
        // Which also keeps the last administrator, who is the one asking.
        if account.id == admin {
            return Ok(Err((409, "You cannot delete your own account.")));
        }
        for sql in [
            "DELETE FROM subscriptions WHERE user_id = ?",
            "DELETE FROM saved_things WHERE user_id = ?",
            "DELETE FROM invites WHERE createdBy = ?",
            "DELETE FROM users WHERE id = ?",
        ] {
            change.execute(sql, [account.id])?;
        }
        change.commit()?;
        Ok(Ok(()))
    }
}

fn insert_user(connection: &Connection, user: &NewUser) -> Result<i64> {
    connection.execute(
        "INSERT INTO users (username, password_hash, isAdmin, oidc_sub, oidc_refresh_token, oidc_token_expires_at, groups) VALUES (?, ?, ?, ?, ?, ?, ?)",
        params![
            user.username,
            user.password_hash,
            user.is_admin,
            user.oidc_sub,
            user.oidc_refresh_token,
            user.oidc_token_expires_at,
            user.groups
        ],
    )?;
    Ok(connection.last_insert_rowid())
}

/// A status and message for the page.
pub type Refusal = (u16, &'static str);

fn read_account(row: &Row) -> Result<Account> {
    Ok(Account {
        id: row.get("id")?,
        username: row.get::<_, Option<String>>("username")?.unwrap_or_default(),
        is_admin: on(row, "isAdmin")?,
    })
}

fn find_account(connection: &Connection, id: i64) -> Result<Option<Account>> {
    connection
        .prepare_cached("SELECT id, username, isAdmin FROM users WHERE id = ?")?
        .query_row([id], read_account)
        .optional()
}

fn is_last_admin(connection: &Connection, account: &Account) -> Result<bool> {
    let admins: i64 = connection.query_row("SELECT COUNT(*) FROM users WHERE isAdmin = 1", [], |row| row.get(0))?;
    Ok(account.is_admin && admins <= 1)
}
