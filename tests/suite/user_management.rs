use crate::site::{CSRF, PASSWORD, PASSWORD_HASH, Page, Site, no_reddit, session};
use crate::support::{assert_has, assert_lacks, assert_no_match};
use reddont::db::User;
use serde_json::json;

const OWNER: i64 = 1;
const READER: i64 = 2;
const OTHER: i64 = 3;

/// An admin, "owner", and two more accounts, "reader" and "other".
async fn site() -> Site {
    let settings = [("REMOTE_HEADER_LOGIN", "true"), ("REVERSE_PROXY_WHITELIST", "203.0.113.10")];
    let site = Site::start(&settings, no_reddit).await;
    for (username, is_admin) in [("owner", true), ("reader", false), ("other", false)] {
        site.add_user(username, is_admin);
    }
    site.run("UPDATE users SET apiKey = 'reddont_' || username WHERE id < 3", []);
    site
}

fn reader(site: &Site) -> User {
    site.user(READER)
}

async fn edit(site: &Site, id: i64, by: i64, fields: &[(&str, &str)]) -> Page {
    site.post(&format!("/users/{id}/edit"), fields).by(by).await
}

const RENAMED: [(&str, &str); 2] = [("username", "changed"), ("role", "admin")];
const RENAMED_WITH_PASSWORD: [(&str, &str); 4] =
    [("username", "changed"), ("role", "admin"), ("password", "replacement"), ("confirm_password", "replacement")];

/// A subscription, a save and an invite for each account but the owner's.
fn add_related_rows(site: &Site) {
    for id in [READER, OTHER] {
        site.run("INSERT INTO subscriptions (user_id, subreddit) VALUES (?, 'test')", [id]);
        site.run("INSERT INTO saved_things (user_id, fullname, saved_at) VALUES (?, 't3_test', 1)", [id]);
        site.run("INSERT INTO invites (token, createdBy) VALUES ('invite-' || ?1, ?1)", [id]);
    }
}

/// Whose subscriptions, saves and invites there are.
fn related_rows(site: &Site) -> [Vec<String>; 3] {
    [("user_id", "subscriptions"), ("user_id", "saved_things"), ("createdBy", "invites")]
        .map(|(owner, table)| site.texts(&format!("SELECT CAST({owner} AS TEXT) FROM {table} ORDER BY id")))
}

#[tokio::test]
async fn only_admins_see_the_users_after_invites_with_edit_and_delete_and_no_create() {
    let site = site().await;
    let page = site.get("/dashboard").by(OWNER).await;
    let html = page.html();
    let start = html.find(r#"<h2 id="users">"#).unwrap();
    assert!(html.find("<h2>invites</h2>").unwrap() < start);
    let users = &html[start..];
    for part in [r#"href="/users/2/edit""#, r#"href="/users/2/delete""#, "owner (you)"] {
        assert_has(users, part);
    }
    assert_lacks(users, r#"href="/users/1/delete""#);
    assert_no_match(users, "(?i)create|password|reddont_reader");
    assert_lacks(site.get("/dashboard").by(READER).await.html(), r#"id="users""#);
}

#[tokio::test]
async fn editing_and_deleting_need_a_signed_in_admin_even_for_direct_posts() {
    let site = site().await;
    let before = reader(&site);
    for route in ["/users/2/edit", "/users/2/delete"] {
        assert_eq!(site.get(route).by(READER).await.status, 403);
        assert_eq!(site.post(route, &RENAMED).by(READER).await.status, 403);
        for page in [site.get(route).await, site.post(route, &RENAMED).await] {
            assert!(page.goes_to().starts_with("/login?"));
        }
        // Nor does an admin's post count without the CSRF token.
        let fields = [("_csrf", "wrong"), ("username", "changed"), ("role", "admin")];
        assert_eq!(site.post(route, &fields).by(OWNER).await.status, 403);
    }
    assert_eq!(reader(&site), before);
}

#[tokio::test]
async fn forms_have_csrf_tokens_and_never_show_another_accounts_credentials() {
    let site = site().await;
    site.run(
        "UPDATE users SET redditAuthHeaders = 'private-cookie', oidc_refresh_token = 'private-refresh' WHERE id = 2",
        [],
    );
    for action in ["edit", "delete"] {
        let page = site.get(&format!("/users/2/{action}")).by(OWNER).await;
        assert_has(page.html(), &format!(r#"name="_csrf" value="{CSRF}""#));
        assert_has(page.html(), &format!(r#"action="/users/2/{action}" method="POST""#));
        assert_has(page.html(), r#"href="/dashboard#users""#);
        for hidden in [PASSWORD_HASH.trim(), "reddont_reader", "private-cookie", "private-refresh"] {
            assert_lacks(page.html(), hidden);
        }
    }
}

#[tokio::test]
async fn usernames_are_escaped_in_the_list_the_form_and_the_deletion_page() {
    let site = site().await;
    let username = r#"reader"><img src=x onerror=alert(1)>"#;
    assert_eq!(edit(&site, READER, OWNER, &[("username", username), ("role", "user")]).await.status, 302);
    assert_eq!(reader(&site).username, username);
    for route in ["/dashboard", "/users/2/edit", "/users/2/delete"] {
        let page = site.get(route).by(OWNER).await;
        assert_lacks(page.html(), "<img src=x");
        assert_has(page.html(), "reader&quot;&gt;&lt;img src=x onerror=alert(1)&gt;");
    }
}

#[tokio::test]
async fn renaming_yourself_keeps_your_session_and_api_key() {
    let site = site().await;
    let token = session(json!({ "id": OWNER, "username": "owner" }));
    let fields = [("username", "renamed-owner"), ("role", "admin")];
    assert_eq!(site.post("/users/1/edit", &fields).with_session(&token).await.status, 302);
    assert_has(site.get("/dashboard").with_session(&token).await.html(), "renamed-owner (you)");
    assert_eq!(site.get("/users/2/edit").with_session(&token).await.status, 200);
    let api = site.get("/api/v1/whoami").header("x-api-key", "reddont_owner").await.json();
    assert_eq!((&api["username"], &api["isAdmin"]), (&json!("renamed-owner"), &json!(true)));
}

#[tokio::test]
async fn renaming_and_promoting_keep_a_blank_password_and_the_rest_of_the_account() {
    let site = site().await;
    site.run("UPDATE users SET themePreference = 'dark', oidc_sub = 'linked-identity' WHERE id = 2", []);
    let before = reader(&site);
    let fields = [("username", " renamed "), ("role", "admin"), ("password", ""), ("confirm_password", "")];
    let page = edit(&site, READER, OWNER, &fields).await;
    assert_eq!(page.goes_to(), "/dashboard?message=user-updated#users");
    assert_eq!(reader(&site), User { username: "renamed".into(), is_admin: true, ..before });
    assert_eq!(site.get("/users/3/edit").by(READER).await.status, 200);
    let login = site.post("/login", &[("username", "renamed"), ("password", PASSWORD)]).await;
    assert_eq!(login.goes_to(), "/");
}

#[tokio::test]
async fn a_reset_password_is_the_only_one_that_signs_in() {
    let site = site().await;
    let fields =
        [("username", "reader"), ("role", "user"), ("password", "replacement"), ("confirm_password", "replacement")];
    assert_eq!(edit(&site, READER, OWNER, &fields).await.status, 302);
    let old = site.post("/login", &[("username", "reader"), ("password", PASSWORD)]).await;
    assert_has(old.html(), "Invalid credentials");
    let new = site.post("/login", &[("username", "reader"), ("password", "replacement")]).await;
    assert_eq!(new.goes_to(), "/");
}

#[tokio::test]
async fn invalid_names_roles_and_passwords_change_nothing() {
    let site = site().await;
    let before = reader(&site);
    let (name, role) = (("username", "reader"), ("role", "admin"));
    for (fields, status) in [
        (vec![("username", " "), role], 400),
        (vec![("username", "owner"), role], 409),
        (vec![name, ("role", "invalid")], 400),
        (vec![name, role, ("password", "different"), ("confirm_password", "mismatch")], 400),
        (vec![name, role, ("password", ""), ("confirm_password", "unexpected")], 400),
        (vec![], 400),
        (vec![name], 400),
        (vec![role], 400),
        // Nested form values.
        (vec![name, role, ("username[]", "nested")], 400),
        (vec![("username[name]", "changed"), role], 400),
        (vec![name, role, ("role[]", "admin")], 400),
        (vec![name, role, ("password[]", "replacement"), ("confirm_password", "replacement")], 400),
        (vec![name, role, ("password", "replacement"), ("confirm_password[]", "replacement")], 400),
    ] {
        assert_eq!(edit(&site, READER, OWNER, &fields).await.status, status, "{fields:?}");
        assert_eq!(reader(&site), before, "{fields:?}");
    }
}

#[tokio::test]
async fn the_last_admin_and_your_own_account_stay_but_another_admin_lets_you_step_down() {
    let site = site().await;
    let step_down = [("username", "owner"), ("role", "user")];
    let refused = edit(&site, OWNER, OWNER, &step_down).await;
    assert_eq!(refused.status, 409);
    assert_has(refused.text(), "Keep at least one administrator.");
    assert_eq!(site.get("/users/1/delete").by(OWNER).await.status, 409);
    assert_eq!(site.post("/users/1/delete", &[]).by(OWNER).await.status, 409);
    assert!(site.user(OWNER).is_admin);

    site.run("UPDATE users SET isAdmin = 1 WHERE id = 2", []);
    assert_eq!(edit(&site, OWNER, OWNER, &step_down).await.status, 302);
    assert!(!site.user(OWNER).is_admin);
    assert_eq!(site.get("/users/2/edit").by(OWNER).await.status, 403);
}

/// Another admin takes the owner's admin rights away, by demotion or deletion.
async fn remove_owner(site: &Site, change: &str) {
    let page = match change {
        "demoted" => edit(site, OWNER, OTHER, &[("username", "owner"), ("role", "user")]).await,
        _ => site.post("/users/1/delete", &[]).by(OTHER).await,
    };
    assert_eq!(page.status, 302);
}

#[tokio::test]
async fn a_password_reset_is_refused_if_its_admin_goes_while_it_is_hashed() {
    for change in ["demoted", "deleted"] {
        let site = site().await;
        site.run("UPDATE users SET isAdmin = 1 WHERE id = 3", []);
        let before = reader(&site);
        let request = site.post("/users/2/edit", &RENAMED_WITH_PASSWORD).by(OWNER);
        let page = site.while_paused("password", request, remove_owner(&site, change)).await;
        assert_eq!(page.status, 403);
        assert_has(page.text(), "Only admins can access this route.");
        assert_eq!(reader(&site), before);
    }
}

#[tokio::test]
async fn an_account_deleted_while_its_password_is_hashed_is_not_made_again() {
    let site = site().await;
    let request = site.post("/users/2/edit", &RENAMED_WITH_PASSWORD).by(OWNER);
    let page = site
        .while_paused("password", request, async {
            assert_eq!(site.post("/users/2/delete", &[]).by(OWNER).await.status, 302);
            // Nor confused with one that takes its name.
            let fields = [("username", "reader"), ("role", "user")];
            assert_eq!(edit(&site, OTHER, OWNER, &fields).await.status, 302);
        })
        .await;
    assert_eq!(page.status, 404);
    assert_has(page.text(), "User not found.");
    assert_eq!(site.app.db.user(READER).unwrap(), None);
    let other = site.user(OTHER);
    assert_eq!((other.username.as_str(), other.is_admin), ("reader", false));
    assert_eq!(other.password_hash.unwrap(), PASSWORD_HASH.trim());
}

#[tokio::test]
async fn a_name_taken_while_the_password_is_hashed_rejects_the_whole_edit() {
    let site = site().await;
    let before = reader(&site);
    let request = site.post("/users/2/edit", &RENAMED_WITH_PASSWORD).by(OWNER);
    let page = site
        .while_paused("password", request, async {
            let fields = [("username", "changed"), ("role", "user")];
            assert_eq!(edit(&site, OTHER, OWNER, &fields).await.status, 302);
        })
        .await;
    assert_eq!(page.status, 409);
    assert_has(page.text(), "That username is already in use.");
    assert_eq!(reader(&site), before);
    assert_eq!(site.user(OTHER).username, "changed");
}

#[tokio::test]
async fn admins_stepping_down_at_once_leave_one() {
    let site = site().await;
    site.run("UPDATE users SET isAdmin = 1 WHERE id = 3", []);
    let before = site.user(OWNER);
    let fields =
        [("username", "owner"), ("role", "user"), ("password", "replacement"), ("confirm_password", "replacement")];
    let request = site.post("/users/1/edit", &fields).by(OWNER);
    let page = site
        .while_paused("password", request, async {
            let fields = [("username", "other"), ("role", "user")];
            assert_eq!(edit(&site, OTHER, OTHER, &fields).await.status, 302);
        })
        .await;
    assert_eq!(page.status, 409);
    assert_has(page.text(), "Keep at least one administrator.");
    assert_eq!(site.user(OWNER), before);
    assert!(!site.user(OTHER).is_admin);
}

#[tokio::test]
async fn a_deletion_is_refused_if_its_admin_goes_while_their_sign_on_is_refreshed() {
    for change in ["demoted", "deleted"] {
        let site = site().await;
        site.run("UPDATE users SET isAdmin = 1 WHERE id = 3", []);
        site.run("UPDATE users SET oidc_sub = 'owner-sso', oidc_token_expires_at = 1 WHERE id = 1", []);
        add_related_rows(&site);
        let before = (reader(&site), related_rows(&site));
        let request = site.post("/users/2/delete", &[]).by(OWNER);
        let page = site.while_paused("refresh", request, remove_owner(&site, change)).await;
        assert_eq!((page.status, page.text()), (403, "Only admins can access this route."));
        assert_eq!((reader(&site), related_rows(&site)), before);
    }
}

#[tokio::test]
async fn a_proxys_groups_end_access_and_untrusted_headers_cannot_give_it_back() {
    let site = site().await;
    let before = reader(&site);
    for route in ["/users/2/edit", "/users/2/delete"] {
        let denied = site.post(route, &RENAMED).by(OWNER).header("remote-groups", "readers").await;
        assert_eq!(denied.status, 403);
        assert!(!site.user(OWNER).is_admin);
        let forged = site.post(route, &RENAMED).by(OWNER).header("remote-groups", "admin");
        assert_eq!(forged.header("x-test-peer", "198.51.100.7").await.status, 403);
        assert_eq!(reader(&site), before);
    }
}

#[tokio::test]
async fn unknown_and_malformed_ids_change_no_account() {
    let site = site().await;
    let before = reader(&site);
    for id in ["999", "0", "2abc", "2.0", "-2"] {
        for action in ["edit", "delete"] {
            let route = format!("/users/{id}/{action}");
            assert_eq!(site.get(&route).by(OWNER).await.status, 404, "{route}");
            assert_eq!(site.post(&route, &RENAMED).by(OWNER).await.status, 404, "{route}");
        }
    }
    assert_eq!(reader(&site), before);
}

#[tokio::test]
async fn deleting_an_account_removes_only_what_was_its_own_and_ends_its_session_and_key() {
    let site = site().await;
    add_related_rows(&site);
    assert_eq!(site.get("/users/2/delete").by(OWNER).await.status, 200);
    assert_eq!(reader(&site).username, "reader");

    let page = site.post("/users/2/delete", &[]).by(OWNER).await;
    assert_eq!(page.goes_to(), "/dashboard?message=user-deleted#users");
    assert_eq!(site.app.db.user(READER).unwrap(), None);
    assert_eq!(related_rows(&site), [["3"], ["3"], ["3"]]);
    assert!(site.get("/dashboard").by(READER).await.goes_to().starts_with("/login?"));
    assert_eq!(site.get("/api/v1/whoami").header("x-api-key", "reddont_reader").await.status, 401);
    assert_eq!(site.user(OTHER).username, "other");
}

#[tokio::test]
async fn a_deletion_that_fails_anywhere_changes_nothing() {
    for table in ["subscriptions", "saved_things", "invites", "users"] {
        let site = site().await;
        add_related_rows(&site);
        site.run("UPDATE invites SET usedAt = '2026-01-01 00:00:00' WHERE createdBy = 2", []);
        let before = (reader(&site), related_rows(&site), site.texts("SELECT usedAt FROM invites ORDER BY id"));
        let failing = site.failing("DELETE", table);
        let page = site.post("/users/2/delete", &[]).by(OWNER).await;
        assert_eq!(page.goes_to(), "/dashboard?message=user-delete-failed#users");
        drop(failing);
        let after = (reader(&site), related_rows(&site), site.texts("SELECT usedAt FROM invites ORDER BY id"));
        assert_eq!(after, before, "{table}");
        assert_eq!(site.get("/dashboard").by(READER).await.status, 200);
        assert_eq!(site.get("/api/v1/whoami").header("x-api-key", "reddont_reader").await.status, 200);
    }
}

#[tokio::test]
async fn a_failed_update_says_so_and_keeps_the_account() {
    let site = site().await;
    let before = reader(&site);
    let failing = site.failing("UPDATE", "users");
    let page = edit(&site, READER, OWNER, &RENAMED_WITH_PASSWORD).await;
    assert_eq!(page.status, 500);
    assert_has(page.text(), "Failed to update user. Try again.");
    drop(failing);
    assert_eq!(reader(&site), before);
}
