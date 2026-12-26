//! The reader's preferences, and an admin's invites and accounts.
use super::Page;
use super::format::short_span;
use super::layout::{Here, script};
use crate::db::{Account, Invite, User};
use crate::reddit_auth;
use crate::reddit_cleanup;
use jiff::civil::DateTime;
use jiff::tz::Offset;
use maud::{Html, html};

pub struct Dashboard<'a> {
    pub user: &'a User,
    pub message: Option<&'a str>,
    /// Whether the administrator keeps everyone from writing to Reddit.
    pub instance_read_only: bool,
    pub credential: &'a reddit_auth::Status,
    pub app: &'a reddit_auth::Status,
    /// "cookie" or "oauth": which of the two goes first.
    pub primary: &'a str,
    /// How requests to Reddit sign in, in words.
    pub plan: &'a str,
    pub cleanup: Option<&'a reddit_cleanup::Status>,
    /// The name of the Reddit account the reader writes as.
    pub account: Option<&'a str>,
    /// The addresses that may use the API, and whether the administrator chose
    /// them.
    pub api_sources: &'a str,
    pub api_sources_configured: bool,
    pub is_admin: bool,
    /// None for a reader with no invites to show.
    pub invites: Option<&'a [Invite]>,
    /// Every account, for an admin.
    pub accounts: &'a [Account],
}

/// How long ago SQLite's CURRENT_TIMESTAMP was: UTC, written without a zone.
fn since(timestamp: &str) -> String {
    let time = DateTime::strptime("%Y-%m-%d %H:%M:%S", timestamp).and_then(|time| Offset::UTC.to_timestamp(time));
    time.map(|time| short_span(time.as_second() as f64)).unwrap_or_default()
}

/// A preference's checkbox, with a note under it.
fn checkbox(id: &str, name: &str, checked: bool, label: &str, help: Option<&str>) -> Html {
    let help_id = format!("{id}-help");
    html! {
        label for=(id) {
            input type="checkbox" id=(id) name=(name) value="1" checked[checked] aria-describedby=[help.map(|_| &help_id)];
            "\u{a0}" (label)
        }
        @if let Some(help) = help { p.dashboard-help id=(help_id) { (help) } }
    }
}

impl Dashboard<'_> {
    pub fn page(&self, page: &Page) -> Html {
        let content = html! {
            div.hero {
                h1 { "dashboard" }
                @if let Some(message) = self.message { div.dashboard-error-message { (message) } }
                h2 { "preferences" }
                (self.preferences(page))
                (self.cleanup(page))
                h2 { "api key" }
                (self.api_key(page))
                (self.invites(page))
                @if self.is_admin { (self.accounts()) }
            }
        };
        page.layout("dashboard", &Here::named("preferences", "/dashboard"), content)
    }

    fn preferences(&self, page: &Page) -> Html {
        let user = self.user;
        let theme = user.theme_preference.as_deref().unwrap_or("");
        let themes =
            [("auto", "Auto (system preference)"), ("light", "Light"), ("dark", "Dark"), ("res", "RES Night Mode")];
        let row = |checkbox: Html| html! { div style="margin-top: 15px;" { (checkbox) } };
        html! {
            form action="/update-preferences" method="POST" autocomplete="off" {
                (page.csrf_field())
                div {
                    @if !self.instance_read_only { input type="hidden" name="readOnly" value="0"; }
                    label for="pref-read-only" {
                        input #pref-read-only type="checkbox" name="readOnly" value="1" checked[self.instance_read_only || user.read_only] disabled[self.instance_read_only] aria-describedby="pref-read-only-help";
                        "\u{a0}Read-only"
                    }
                    p #pref-read-only-help.dashboard-help {
                        @if self.instance_read_only { "The administrator has locked this instance to read-only." }
                        @else { "Uncheck to post, vote, and reply using your own Reddit session cookie or bearer token." }
                    }
                }
                (row(checkbox("pref-infinite-scroll", "infiniteScroll", user.infinite_scroll, "Enable Never Ending Reddit (infinite scroll)", None)))
                (row(checkbox("pref-high-res-thumbnails", "highResThumbnails", user.high_res_thumbnails, "Use High Resolution Thumbnails (disable for low bandwidth)", None)))
                (row(checkbox("pref-show-nsfw-thumbnails", "showNsfwThumbnails", user.show_nsfw_thumbnails, "Don't hide thumbnails for 18+ content", None)))
                (row(checkbox("pref-enable-saving", "enableSaving", user.enable_saving, "Enable saved posts and comments", Some("Adds save to posts and comments, and a saved page to your account links. Turning this off hides what you saved without deleting it."))))
                (row(checkbox("pref-follow-reddit-collapse", "followRedditCollapse", user.follow_reddit_collapse, "Collapse comments that Reddit collapses", Some("Comments Reddit folds, such as those with a comment score below threshold, start collapsed with Reddit's reason beside the author. Turn this off to open every comment."))))
                div style="margin-top: 15px;" {
                    label for="pref-theme" style="display: block; margin-bottom: 5px;" { "Theme Preference:" }
                    select id="pref-theme" name="themePreference" style="padding: 5px; background-color: var(--bg-color-muted); color: var(--text-color); border: 1px solid var(--text-color-muted); border-radius: 4px;" {
                        @for (value, label) in themes {
                            option value=(value) selected[value == theme] { (label) }
                        }
                    }
                }
                (self.reddit_authentication())
                button type="submit" style="margin-top: 20px;" { "Save Preferences" }
            }
        }
    }

    fn reddit_authentication(&self) -> Html {
        let user = self.user;
        html! {
            fieldset #reddit-authentication.dashboard-fieldset {
                legend { "reddit authentication - burner account only" }
                p.dashboard-help { "If Reddit blocks your feed, add a cookie or bearer token from a signed-in burner account, a Reddit OAuth app, or both, and save your preferences. Leave a field blank to keep what you saved there." }
                p.dashboard-help { "Current: " (self.credential.description) }
                p.dashboard-help { "Requests use " (self.plan) "." }

                label for="reddit-auth-type" { "Credential Type" }
                select id="reddit-auth-type" name="redditAuthType" {
                    option value="auto" selected { "Auto-detect" }
                    option value="cookie" { "Cookie header" }
                    option value="reddit_session" { "reddit_session cookie" }
                    option value="bearer" { "Bearer token" }
                }
                label for="reddit-auth-credential" { "Reddit Credential" }
                textarea #reddit-auth-credential.dashboard-textarea name="redditAuthCredential" rows="6" autocomplete="off" autocapitalize="off" spellcheck="false" placeholder="Cookie: reddit_session=...; token_v2=...\nAuthorization: Bearer ..." {}
                div {
                    (checkbox("share-reddit-cookie", "shareRedditCookie", user.share_reddit_cookie, "Allow other users on this instance to fall back to my Reddit cookie", Some("Users without their own Reddit authentication will make requests using your account. Only cookies are shared; the saved value stays hidden. Uncheck this option or clear your credential to stop sharing.")))
                }
                @if self.credential.configured {
                    (checkbox("clear-reddit-auth", "clearRedditAuth", false, "Clear saved Reddit credential", None))
                }

                label for="reddit-oauth-app-id" { "Reddit OAuth App ID" }
                input #reddit-oauth-app-id type="text" name="redditOAuthAppId" maxlength="40" autocomplete="off" autocapitalize="off" spellcheck="false" aria-describedby="reddit-oauth-app-id-help";
                p #reddit-oauth-app-id-help.dashboard-help {
                    "Like teddit's use_reddit_oauth: reddont asks Reddit for the app's token and reads oauth.reddit.com with it, signed in to no account. Create an \"installed app\" at "
                    a href="https://old.reddit.com/prefs/apps/" target="_blank" rel="noopener noreferrer" { "old.reddit.com/prefs/apps" }
                    " and paste the ID shown under its name."
                }
                p.dashboard-help { "Current app: " (self.app.description) }
                div {
                    (checkbox("share-reddit-oauth", "shareRedditOAuth", user.share_reddit_oauth, "Allow other users on this instance to fall back to my OAuth app", Some("Users without their own Reddit authentication will make requests with your app's token. The app ID stays hidden. Uncheck this option or clear your app to stop sharing.")))
                }
                @if self.app.configured {
                    (checkbox("clear-reddit-oauth", "clearRedditOAuth", false, "Clear saved OAuth app", None))
                }

                label for="reddit-auth-primary" { "Try First" }
                select id="reddit-auth-primary" name="redditAuthPrimary" aria-describedby="reddit-auth-primary-help" {
                    option value="cookie" selected[self.primary == "cookie"] { "Cookie or bearer token" }
                    option value="oauth" selected[self.primary == "oauth"] { "OAuth app" }
                }
                p #reddit-auth-primary-help.dashboard-help { "For reading, reddont tries these methods in order. Writes always use your own session cookie or bearer token." }
            }
        }
    }

    /// Delete all and Edit all. They use the same write credential as posting,
    /// so they need Read-only unchecked.
    fn cleanup(&self, page: &Page) -> Html {
        let is_running = self.cleanup.is_some_and(|cleanup| cleanup.running);
        let is_off = !page.can_write || is_running;
        let whose = self.account.map_or("your Reddit account".into(), |name| format!("u/{name}"));
        html! {
            fieldset #reddit-cleanup.dashboard-fieldset.danger-zone {
                legend { "delete or edit all reddit posts - burner account only" }
                p.dashboard-help {
                    "Deletes, or replaces the text of, every post " (whose) " made on Reddit, and every comment too if you include them. They go one at a time, with your own session cookie or bearer token. Edit all leaves link posts and archived posts as they are. Reddit lists only the newest 1,000 posts and 1,000 comments; Delete all lists again as it goes to reach older ones. This cannot be undone."
                }
                @if let Some(cleanup) = self.cleanup {
                    p #cleanup-status.dashboard-help role="status" data-running=[is_running.then_some("1")] { (cleanup.summary) }
                }
                @if !page.can_write {
                    p.dashboard-help {
                        @if self.instance_read_only { "The administrator has locked this instance to read-only." }
                        @else { "Uncheck Read-only and save your own session cookie or bearer token to use these." }
                    }
                }
                form #cleanup-form action="/reddit/cleanup" method="POST" data-account=[self.account] {
                    (page.csrf_field())
                    input type="hidden" name="confirmed" value="";
                    label for="cleanup-include-comments" {
                        input #cleanup-include-comments type="checkbox" name="includeComments" value="1";
                        "\u{a0}Include my comments"
                    }
                    label for="cleanup-text" { "Replacement text, for Edit all" }
                    textarea #cleanup-text.dashboard-textarea name="text" rows="3" maxlength=(reddit_cleanup::MAX_TEXT_LENGTH) autocomplete="off" aria-describedby="cleanup-text-help" {}
                    p #cleanup-text-help.dashboard-help { "Edit all puts this text in place of each one's text." }
                    div.cleanup-actions {
                        button.danger-btn type="submit" name="action" value="delete" disabled[is_off] { "Delete all reddit posts" }
                        button.danger-btn type="submit" name="action" value="edit" disabled[is_off] { "Edit all reddit posts" }
                    }
                }
                @if is_running && page.can_write {
                    form #cleanup-stop action="/reddit/cleanup/stop" method="POST" {
                        (page.csrf_field())
                        button type="submit" { "Stop" }
                    }
                }
                (script(include_str!("scripts/cleanup.js")))
            }
        }
    }

    fn api_key(&self, page: &Page) -> Html {
        let key = self.user.api_key.as_deref();
        html! {
            fieldset.dashboard-fieldset {
                legend { "personal api key" }
                p.dashboard-help {
                    "Use this key to read feeds without logging in, e.g. from scripts. Access is additionally restricted by the "
                    code { "API_WHITELIST" } " environment variable."
                }
                p.dashboard-help {
                    "Allowed source addresses: " strong { (self.api_sources) }
                    @if !self.api_sources_configured { " (default)" }
                }
                @if let Some(key) = key {
                    label for="api-key" { "Your key" }
                    input #api-key.api-key-input type="text" value=(key) readonly onclick="this.select()";
                    p.dashboard-help {
                        "Example: "
                        code { "curl -k -H \"X-API-Key: " (key) "\" https://reddont.local:3000/api/v1/r/buildapcsales/new.rss" }
                    }
                } @else {
                    p.dashboard-help { "no api key generated yet" }
                }
                div.api-key-actions {
                    form action="/api-key/regenerate" method="POST" {
                        (page.csrf_field())
                        button type="submit" { @if key.is_some() { "Regenerate key" } @else { "Generate key" } }
                    }
                    @if key.is_some() {
                        form action="/api-key/revoke" method="POST" {
                            (page.csrf_field())
                            button type="submit" { "Revoke key" }
                        }
                    }
                }
            }
        }
    }

    fn invites(&self, page: &Page) -> Html {
        if !self.is_admin && self.invites.is_none() {
            return html! { p { "you aren't an admin and therefore there is nothing to see here yet" } };
        }
        html! {
            h2 { "invites" }
            @if let Some(invites) = self.invites {
                table.invite-table {
                    tr {
                        @for column in ["link", "created", "claimed", "delete"] { th.invite-table-header { (column) } }
                    }
                    @for invite in invites {
                        tr {
                            td.invite-link { a href={ "/register?token=" (invite.token) } { (invite.token) } }
                            td { (invite.created_at.as_deref().map(since).unwrap_or_default()) " ago" }
                            td {
                                @if let Some(used) = &invite.used_at { (since(used)) " ago" } @else { "unclaimed" }
                            }
                            td {
                                form.invite-delete action={ "/delete-invite/" (invite.id) } method="POST" {
                                    (page.csrf_field())
                                    button type="submit" { "delete" }
                                }
                            }
                        }
                    }
                }
            }
            @if self.is_admin {
                form.invite-create action="/create-invite" method="POST" {
                    (page.csrf_field())
                    button type="submit" { "create invite" }
                }
            }
        }
    }

    fn accounts(&self) -> Html {
        html! {
            h2 #users { "users" }
            table.users-table {
                thead {
                    tr { @for column in ["username", "role", "actions"] { th scope="col" { (column) } } }
                }
                tbody {
                    @for account in self.accounts {
                        @let is_reader = account.id == self.user.id;
                        tr {
                            td { (account.username) @if is_reader { " (you)" } }
                            td { @if account.is_admin { "administrator" } @else { "user" } }
                            td {
                                div.user-actions {
                                    a href={ "/users/" (account.id) "/edit" } aria-label={ "Edit " (account.username) } { "edit" }
                                    @if !is_reader {
                                        a href={ "/users/" (account.id) "/delete" } aria-label={ "Delete " (account.username) } { "delete" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
