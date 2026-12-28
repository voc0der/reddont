//! Registering, signing in, sessions, invites, preferences and API keys.
use crate::site::{CSRF, PASSWORD, PASSWORD_HASH, Page, Site, claims, no_reddit, session};
use crate::support::{assert_has, assert_lacks, assert_matches, map, now};
use reddont::crypto::sign_token;
use serde_json::json;

const OWNER: i64 = 1;
const READER: i64 = 2;

async fn empty_site() -> Site {
    let settings = [("REMOTE_HEADER_LOGIN", "true"), ("REVERSE_PROXY_WHITELIST", "203.0.113.10")];
    Site::start(&settings, no_reddit).await
}

/// An admin, "owner", and "reader".
async fn site() -> Site {
    let site = empty_site().await;
    assert_eq!((site.add_user("owner", true), site.add_user("reader", false)), (OWNER, READER));
    site
}

#[track_caller]
fn assert_redirect(page: &Page, path: &str, query: &[(&str, &str)]) {
    assert_eq!(page.redirect(), (path.to_string(), map(query)));
}

/// Makes an invite and returns its ID and token.
async fn invite(site: &Site, creator: i64) -> (i64, String) {
    assert_eq!(site.post("/create-invite", &[]).by(creator).await.goes_to(), "/dashboard");
    site.db
        .query_row("SELECT id, token FROM invites ORDER BY id DESC", [], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
}

const NEWCOMER: [(&str, &str); 3] = [("username", "newcomer"), ("password", "pw"), ("confirm_password", "pw")];

#[tokio::test]
async fn the_first_account_needs_no_invite_and_becomes_the_admin() {
    let site = empty_site().await;
    assert_has(site.get("/register").await.html(), r#"<button type="submit">register</button>"#);

    let fields = [("username", "owner"), ("password", "owner-password"), ("confirm_password", "owner-password")];
    let registered = site.post("/register", &fields).await;
    assert_eq!(registered.goes_to(), "/");
    assert_eq!(claims(&registered.session().unwrap())["username"], "owner");
    let owner = site.find("owner").unwrap();
    assert!(owner.is_admin);
    // The settings every release has used.
    assert!(owner.password_hash.unwrap().starts_with("$argon2id$v=19$m=65536,t=2,p=1$"));
    let signed_in = site.post("/login", &fields[..2]).await;
    assert_eq!(signed_in.goes_to(), "/");
}

#[tokio::test]
async fn later_accounts_need_an_invite() {
    let site = site().await;
    for (route, message) in
        [("/register", "this instance requires an invite"), ("/register?token=unknown", "this invite token is invalid")]
    {
        let page = site.get(route).await;
        assert_has(page.html(), message);
        assert_matches(page.html(), r#"<button type="submit" disabled[^>]*>"#);
    }
    assert_has(site.post("/register", &NEWCOMER).await.text(), "this instance requires an invite");
    assert_eq!(site.find("newcomer"), None);
}

#[tokio::test]
async fn an_invite_registers_exactly_one_account() {
    let site = site().await;
    let (id, token) = invite(&site, OWNER).await;
    assert_matches(&token, "^[0-9a-f]{32}$");
    assert_eq!(site.number("SELECT createdBy FROM invites"), OWNER);
    let dashboard = site.get("/dashboard").by(OWNER).await;
    assert_has(dashboard.html(), &format!(r#"href="/register?token={token}""#));
    assert_matches(dashboard.html(), "<td>[0-9]s ago</td><td>unclaimed</td>");

    let route = format!("/register?token={token}");
    let used = || site.texts(&format!("SELECT usedAt FROM invites WHERE id = {id}")).remove(0);
    for (fields, status, message) in [
        (vec![("username", "newcomer"), ("password", "pw")], 400, "All fields are required"),
        (
            vec![("username", "newcomer"), ("password", "pw"), ("confirm_password", "other")],
            200,
            "passwords do not match, try again",
        ),
        (
            vec![("username", "owner"), ("password", "pw"), ("confirm_password", "pw")],
            200,
            "user by the name &quot;owner&quot; exists",
        ),
    ] {
        let page = site.post(&route, &fields).await;
        assert_eq!(page.status, status);
        assert_has(page.text(), message);
    }
    assert_eq!(used(), "");

    assert_eq!(site.post(&route, &NEWCOMER).await.goes_to(), "/");
    assert!(!site.find("newcomer").unwrap().is_admin);
    assert_ne!(used(), "");

    assert_has(site.get(&route).await.text(), "this invite has been claimed");
    let second = [("username", "second"), ("password", "pw"), ("confirm_password", "pw")];
    assert_has(site.post(&route, &second).await.text(), "this invite has been claimed");
    assert_eq!(site.find("second"), None);
}

#[tokio::test]
async fn an_invite_someone_else_uses_first_registers_nobody() {
    let site = site().await;
    let (id, token) = invite(&site, OWNER).await;
    let request = site.post(&format!("/register?token={token}"), &NEWCOMER);
    let page = site
        .while_paused("password", request, async {
            site.run("UPDATE invites SET usedAt = CURRENT_TIMESTAMP WHERE id = ?", [id]);
        })
        .await;
    assert_has(page.text(), "this invite has been claimed");
    assert_eq!(site.find("newcomer"), None);
}

#[tokio::test]
async fn only_admins_create_invites_with_a_form() {
    let site = site().await;
    let form = format!(
        r#"<form class="invite-create" action="/create-invite" method="POST"><input type="hidden" name="_csrf" value="{CSRF}">"#
    );
    assert_has(site.get("/dashboard").by(OWNER).await.html(), &form);

    // The session cookie comes along on a link from another site, but a link
    // can't make an invite, and neither can a form without the token.
    assert_eq!(site.get("/create-invite").by(OWNER).await.status, 404);
    let forged = site.post("/create-invite", &[]).cookies("").by(OWNER).await;
    assert_eq!((forged.status, forged.text()), (403, "Invalid CSRF token"));

    let refused = site.post("/create-invite", &[]).by(READER).await;
    assert_eq!((refused.status, refused.text()), (403, "Only admins can access this route."));
    assert_eq!(site.number("SELECT COUNT(*) FROM invites"), 0);
}

#[tokio::test]
async fn only_admins_and_an_invites_creator_delete_it_with_a_form() {
    let site = site().await;
    let invites = || site.texts("SELECT CAST(id AS TEXT) FROM invites ORDER BY id");
    let remove = |id: i64, by: i64| site.post(&format!("/delete-invite/{id}"), &[]).by(by);

    let (owners, _) = invite(&site, OWNER).await;
    let form = format!(
        r#"<form class="invite-delete" action="/delete-invite/{owners}" method="POST"><input type="hidden" name="_csrf" value="{CSRF}">"#
    );
    assert_has(site.get("/dashboard").by(OWNER).await.html(), &form);
    // A link can't delete one.
    assert_eq!(site.get(&format!("/delete-invite/{owners}")).by(OWNER).await.status, 404);

    let refused = remove(owners, READER).await;
    assert_eq!((refused.status, refused.text()), (403, "Only admins and the invite's creator can delete it."));
    assert_eq!(invites(), [owners.to_string()]);
    assert_lacks(site.get("/dashboard").by(READER).await.html(), "invite-table");

    // An admin who made an invite and then lost the role still sees and
    // deletes it, and only it.
    site.run("UPDATE users SET isAdmin = 1 WHERE id = ?", [READER]);
    let (readers, _) = invite(&site, READER).await;
    site.run("UPDATE users SET isAdmin = 0 WHERE id = ?", [READER]);
    let dashboard = site.get("/dashboard").by(READER).await;
    assert_has(dashboard.html(), &format!(r#"action="/delete-invite/{readers}""#));
    assert_lacks(dashboard.html(), &format!(r#"action="/delete-invite/{owners}""#));
    assert_lacks(dashboard.html(), r#"action="/create-invite""#);
    assert_eq!(remove(readers, READER).await.goes_to(), "/dashboard");
    assert_eq!(invites(), [owners.to_string()]);

    // Admins delete anyone's.
    assert_eq!(remove(owners, OWNER).await.goes_to(), "/dashboard");
    assert!(invites().is_empty());
    assert_eq!(remove(owners, OWNER).await.status, 404);
}

const OWNER_LOGIN: [(&str, &str); 2] = [("username", "owner"), ("password", PASSWORD)];

#[tokio::test]
async fn login_signs_in_and_returns_to_the_requested_page() {
    let site = site().await;
    let route = "/login?redirect=%2Fr%2Ftest%3Fsort%3Dnew";
    assert_has(site.get(route).await.html(), r#"action="/login?redirect=%2Fr%2Ftest%3Fsort%3Dnew" method="post""#);

    let signed_in = site.post(route, &OWNER_LOGIN).await;
    assert_eq!(signed_in.goes_to(), "/r/test?sort=new");
    let cookie = signed_in.cookies().remove("auth_token").unwrap();
    let claims = claims(&cookie.value);
    assert_eq!((&claims["id"], &claims["username"]), (&json!(OWNER), &json!("owner")));
    cookie.assert_attributes(&["max-age=432000", "path=/", "httponly", "samesite=lax"]);
    // REDDONT_DISABLE_SSL serves plain HTTP, where a Secure cookie would never return.
    assert!(!cookie.attributes.contains(&"secure".to_string()));
}

#[tokio::test]
async fn login_never_redirects_off_the_site() {
    let site = site().await;
    // URL parsing drops the tab in "/\t/", which leaves a "//" host reference.
    for redirect in [
        "%2F%2Felsewhere.example%2F",
        "https%3A%2F%2Felsewhere.example%2F",
        "%2F%5Celsewhere.example",
        "%2F%09%2Felsewhere.example%2Faccount",
        "javascript%3Aalert(1)",
    ] {
        let page = site.post(&format!("/login?redirect={redirect}"), &OWNER_LOGIN).await;
        assert_eq!(page.goes_to(), "/", "{redirect}");
    }
    let repeated = site.post("/login?redirect=%2Fsubs&redirect=%2F%2Felsewhere.example", &OWNER_LOGIN).await;
    assert_eq!(repeated.goes_to(), "/subs");
}

#[tokio::test]
async fn login_rejects_missing_and_wrong_credentials() {
    let site = site().await;
    for (fields, message) in [
        (vec![], "Both username and password are required."),
        (vec![("username", "owner"), ("password", "wrong")], "Invalid credentials, try again."),
        (vec![("username", "nobody"), ("password", PASSWORD)], "Invalid credentials, try again."),
        // Fields that aren't text.
        (vec![("username[]", "owner"), ("password[]", PASSWORD)], "Both username and password are required."),
    ] {
        let page = site.post("/login", &fields).await;
        assert_has(page.html(), message);
        assert_eq!(page.session(), None);
    }
}

#[tokio::test]
async fn login_takes_a_password_hashed_by_an_earlier_release_in_any_script() {
    let site = site().await;
    site.run("INSERT INTO users (username, password_hash) VALUES ('veteran', ?)", [PASSWORD_HASH.trim()]);
    let accented = "pa55 w\u{f6}rd";
    let reset = [("username", "accented"), ("role", "user"), ("password", accented), ("confirm_password", accented)];
    assert_eq!(site.post("/users/2/edit", &reset).by(OWNER).await.status, 302);
    for (username, password, wrong) in
        [("veteran", "correct horse", "correct horsE"), ("accented", accented, "pa55 word")]
    {
        let refused = site.post("/login", &[("username", username), ("password", wrong)]).await;
        assert_has(refused.html(), "Invalid credentials, try again.");
        let signed_in = site.post("/login", &[("username", username), ("password", password)]).await;
        assert_eq!(signed_in.goes_to(), "/");
    }

    // A stored hash that isn't one matches nothing.
    site.run("INSERT INTO users (username, password_hash) VALUES ('damaged', 'not a hash')", []);
    let damaged = site.post("/login", &[("username", "damaged"), ("password", "not a hash")]).await;
    assert_has(damaged.html(), "Invalid credentials, try again.");
}

#[tokio::test]
async fn login_stops_checking_a_password_after_ten_failures_from_one_address() {
    let site = site().await;
    for guess in 0..10 {
        let page = site.post("/login", &[("username", "reader"), ("password", &format!("guess-{guess}"))]).await;
        assert_has(page.html(), "Invalid credentials, try again.");
    }

    // Past the limit even the right password goes unchecked.
    let refused = site.post("/login", &[("username", "reader"), ("password", PASSWORD)]).await;
    assert_eq!(refused.status, 429);
    assert_has(refused.text(), "Too many failed sign-ins. Try again in 15 minutes.");
    assert_eq!(refused.session(), None);

    // Other accounts still sign in from the same address.
    assert_eq!(site.post("/login", &OWNER_LOGIN).await.goes_to(), "/");
    assert_has(&site.log(), r#"[WARN] Failed sign-in for user "reader" from 127.0.0.1"#);
    assert_has(&site.log(), r#"[WARN] Refused sign-in for user "reader" from 127.0.0.1: too many failed sign-ins"#);
}

#[tokio::test]
async fn a_clients_address_comes_from_x_forwarded_for_only_through_a_listed_proxy() {
    let site = site().await;
    let fail_from = async |peer: &str, forwarded_for: &str| {
        let request = site.post("/login", &[("username", "proxied"), ("password", "wrong")]);
        let page = request.header("x-test-peer", peer).header("x-forwarded-for", forwarded_for).await;
        assert_eq!(page.status, 200);
    };
    fail_from("203.0.113.10", "198.51.100.7").await;
    assert_has(&site.log(), r#"Failed sign-in for user "proxied" from 198.51.100.7"#);
    fail_from("192.0.2.50", "198.51.100.8").await;
    assert_has(&site.log(), r#"Failed sign-in for user "proxied" from 192.0.2.50"#);
    assert_lacks(&site.log(), "198.51.100.8");
}

#[tokio::test]
async fn a_signed_in_reader_goes_home_from_login_and_can_sign_out() {
    let site = site().await;
    assert_eq!(site.get("/login").by(OWNER).await.goes_to(), "/");
    let signed_out = site.get("/logout").by(OWNER).await;
    assert_eq!(signed_out.goes_to(), "/login");
    assert_eq!(signed_out.session().unwrap(), "");
}

#[tokio::test]
async fn an_expired_session_asks_the_reader_to_sign_in_again() {
    let site = site().await;
    let token = session(json!({ "id": OWNER, "exp": now() - 60 }));
    for route in ["/subs", "/users/1/edit"] {
        let page = site.get(route).with_session(&token).await;
        assert_redirect(&page, "/login", &[("redirect", route), ("message", "session-expired")]);
        assert_eq!(page.session().unwrap(), "");
    }
    let login = site.get("/login").with_session(&token).await;
    assert_has(login.html(), "Session expired");
    assert_eq!(login.session().unwrap(), "");
}

#[tokio::test]
async fn a_session_signed_with_another_key_is_discarded() {
    let site = site().await;
    let token = sign_token(&json!({ "id": OWNER }), b"another-secret");
    for route in ["/subs", "/users/1/edit"] {
        let page = site.get(route).with_session(&token).await;
        assert_redirect(&page, "/login", &[("redirect", route)]);
        assert_eq!(page.session().unwrap(), "");
    }
    let login = site.get("/login").with_session(&token).await;
    assert_eq!((login.status, login.session().unwrap().as_str()), (200, ""));
}

#[tokio::test]
async fn a_session_for_a_removed_account_or_nobody_ends() {
    let site = site().await;
    let removed = session(json!({ "id": 9999, "username": "removed" }));
    let nobody = session(json!({}));
    for (token, route) in [(&removed, "/subs"), (&removed, "/users/1/edit"), (&nobody, "/subs")] {
        let page = site.get(route).with_session(token).await;
        assert_redirect(&page, "/login", &[("redirect", route), ("message", "user-not-found")]);
    }
    assert_has(site.get("/login").with_session(&removed).await.html(), "User not found.");
}

#[tokio::test]
async fn a_session_without_an_account_id_is_matched_by_username() {
    let site = site().await;
    let page = site.get("/subs").with_session(&session(json!({ "username": "owner" }))).await;
    assert_eq!(page.status, 200);
}

#[tokio::test]
async fn anonymous_visitors_go_to_login_with_the_page_they_wanted() {
    let site = site().await;
    for route in ["/subs", "/users/1/edit"] {
        assert_redirect(&site.get(route).await, "/login", &[("redirect", route)]);
    }
}

fn roles(site: &Site, username: &str) -> (bool, String) {
    let user = site.find(username).unwrap();
    (user.is_admin, user.groups.unwrap())
}

#[tokio::test]
async fn header_sign_in_creates_an_account_for_the_user_a_trusted_proxy_names() {
    let site = site().await;
    let named = site.get("/login?redirect=%2Fsubs").header("remote-user", "proxied");
    let page = named.header("remote-groups", "staff, admin").await;
    assert_eq!(page.goes_to(), "/subs");
    assert_eq!(claims(&page.session().unwrap())["username"], "proxied");
    assert_eq!(roles(&site, "proxied"), (true, r#"["staff","admin"]"#.into()));

    // A missing groups header gives no admin rights and changes no groups.
    assert_eq!(site.get("/login").header("remote-user", "ungrouped").await.goes_to(), "/");
    assert_eq!(roles(&site, "ungrouped"), (false, "[]".into()));
    site.get("/login").header("remote-user", "proxied").header("remote-groups", "staff").await;
    site.get("/login").header("remote-user", "proxied").await;
    assert_eq!(roles(&site, "proxied"), (false, r#"["staff"]"#.into()));
}

#[tokio::test]
async fn the_admin_flag_keeps_in_step_with_the_proxys_groups() {
    let site = site().await;
    let invite = || site.post("/create-invite", &[]).by(READER);
    assert_eq!(invite().header("remote-groups", "staff,admin").await.status, 302);
    assert_eq!(roles(&site, "reader"), (true, r#"["staff","admin"]"#.into()));
    assert_eq!(site.get("/subs").by(READER).header("remote-groups", "staff").await.status, 200);
    assert_eq!(roles(&site, "reader"), (false, r#"["staff"]"#.into()));
    assert_eq!(invite().await.status, 403);

    // An account is left alone while its groups stay the same.
    let failing = site.failing("UPDATE", "users");
    assert_eq!(site.get("/subs").by(READER).header("remote-groups", "staff, staff").await.status, 200);
    drop(failing);
    assert_eq!(roles(&site, "reader"), (false, r#"["staff"]"#.into()));
}

#[tokio::test]
async fn header_sign_in_shows_the_form_when_the_proxy_names_no_user_or_is_not_trusted() {
    let site = site().await;
    let blank = site.get("/login").header("remote-user", "  ").await;
    let spoofed = site.get("/login").header("remote-user", "spoofed").header("remote-groups", "admin");
    let spoofed = spoofed.header("x-test-peer", "198.51.100.7").await;
    for page in [site.get("/login").await, blank, spoofed] {
        assert_has(page.html(), r#"name="password""#);
        assert_eq!(page.session(), None);
    }
    assert_eq!(site.find("spoofed"), None);
}

#[tokio::test]
async fn header_sign_in_accepts_a_listed_proxy_including_an_ipv4_mapped_address() {
    let site = site().await;
    for (peer, username) in [("203.0.113.10", "via-proxy"), ("::ffff:203.0.113.10", "via-mapped-proxy")] {
        let page = site.get("/login").header("remote-user", username).header("x-test-peer", peer).await;
        assert_eq!(page.goes_to(), "/");
        assert_eq!(claims(&page.session().unwrap())["username"], username);
    }
}

#[tokio::test]
async fn groups_change_admin_rights_only_from_a_trusted_address() {
    let site = site().await;
    let untrusted = site.post("/create-invite", &[]).by(READER).header("remote-groups", "staff,admin");
    assert_eq!(untrusted.header("x-test-peer", "198.51.100.7").await.status, 403);
    assert_eq!(roles(&site, "reader"), (false, "[]".into()));

    let trusted = site.get("/subs").by(READER).header("remote-groups", "staff,admin");
    trusted.header("x-test-peer", "203.0.113.10").await;
    assert_eq!(roles(&site, "reader"), (true, r#"["staff","admin"]"#.into()));
}

#[tokio::test]
async fn preferences_save_and_unchecked_boxes_are_off() {
    let site = site().await;
    let collapse_box = r#"id="pref-follow-reddit-collapse" name="followRedditCollapse" value="1""#;
    // Folding the comments Reddit folds is on until the reader turns it off.
    assert!(site.user(READER).follow_reddit_collapse);
    assert_has(site.get("/dashboard").by(READER).await.html(), &format!("{collapse_box} checked"));

    let shown = || {
        let user = site.user(READER);
        let boxes = [
            user.infinite_scroll,
            user.use_classic_layout,
            user.high_res_thumbnails,
            user.show_nsfw_thumbnails,
            user.enable_saving,
            user.follow_reddit_collapse,
        ];
        (boxes, user.theme_preference.unwrap())
    };
    let boxes = [
        "infiniteScroll",
        "useClassicLayout",
        "highResThumbnails",
        "showNsfwThumbnails",
        "enableSaving",
        "followRedditCollapse",
    ];
    let fields: Vec<(&str, &str)> =
        boxes.map(|name| (name, "1")).into_iter().chain([("themePreference", "dark")]).collect();
    assert_eq!(site.post("/update-preferences", &fields).by(READER).await.goes_to(), "/dashboard");
    assert_eq!(shown(), ([true; 6], "dark".into()));

    site.post("/update-preferences", &[]).by(READER).await;
    assert_eq!(shown(), ([false; 6], "auto".into()));
    assert_has(site.get("/dashboard").by(READER).await.html(), &format!("{collapse_box} aria-describedby"));
}

#[tokio::test]
async fn an_unusable_reddit_credential_is_rejected_without_saving_anything() {
    let site = site().await;
    let fields =
        [("themePreference", "light"), ("redditAuthCredential", "not a credential"), ("redditAuthType", "auto")];
    let page = site.post("/update-preferences", &fields).by(READER).await;
    assert_redirect(&page, "/dashboard", &[("message", "reddit-credential-invalid")]);
    let user = site.user(READER);
    assert_eq!((user.theme_preference.as_deref(), user.reddit_auth_headers), (Some("auto"), None));
}

#[tokio::test]
async fn the_dashboard_opens_with_an_unreadable_stored_credential() {
    let site = site().await;
    site.run("UPDATE users SET redditAuthHeaders = ? WHERE id = 2", [r#"{"cookie":"invalid"}"#]);
    assert_has(site.get("/dashboard").by(READER).await.html(), "Current: not configured");
}

#[tokio::test]
async fn a_reader_can_generate_rotate_and_revoke_their_api_key() {
    let site = site().await;
    let whoami = |key: &str| site.get("/api/v1/whoami").header("x-api-key", key);
    let page = site.post("/api-key/regenerate", &[]).by(READER).await;
    assert_redirect(&page, "/dashboard", &[("message", "api-key-regenerated")]);
    let first = site.user(READER).api_key.unwrap();
    assert!(first.starts_with("reddont_"));
    let identity = whoami(&first).await.json();
    assert_eq!((&identity["username"], &identity["isAdmin"]), (&json!("reader"), &json!(false)));
    let dashboard = site.get("/dashboard?message=api-key-regenerated").by(READER).await;
    assert!(dashboard.html().contains(&format!(r#"value="{first}""#)));
    assert_has(dashboard.html(), "API key regenerated");

    site.post("/api-key/regenerate", &[]).by(READER).await;
    let second = site.user(READER).api_key.unwrap();
    assert_ne!(second, first);
    assert_eq!((whoami(&first).await.status, whoami(&second).await.status), (401, 200));

    let revoked = site.post("/api-key/revoke", &[]).by(READER).await;
    assert_redirect(&revoked, "/dashboard", &[("message", "api-key-revoked")]);
    assert_eq!(site.user(READER).api_key, None);
    assert_eq!(whoami(&second).await.status, 401);
}

#[tokio::test]
async fn malformed_and_unrelated_cookies_are_ignored() {
    let site = site().await;
    let token = session(json!({ "id": OWNER }));
    let cookies =
        format!("=orphan; __proto__=polluted; constructor=x; bad name=x; theme=dark; flag; auth_token={token}");
    assert_eq!(site.get("/subs").cookies(&cookies).await.status, 200);
    let garbled = site.get("/subs").cookies("auth_token=%E0%A4%A").await;
    assert_redirect(&garbled, "/login", &[("redirect", "/subs")]);
}

#[tokio::test]
async fn form_posts_need_a_matching_csrf_token() {
    let site = site().await;
    let token = session(json!({ "id": OWNER }));
    for cookies in [format!("auth_token={token}"), format!("auth_token={token}; csrf_token={}", "x".repeat(40))] {
        let page = site.post("/update-preferences", &[("themePreference", "dark")]).cookies(&cookies).await;
        assert_eq!(page.status, 403);
    }
    assert_eq!(site.user(OWNER).theme_preference.unwrap(), "auto");
}

#[tokio::test]
async fn pages_show_only_their_own_notes_named_by_code_never_text_from_the_address() {
    let site = site().await;
    let login = site.get("/login?message=oidc-failed").await;
    assert_has(login.html(), "OIDC login failed");
    assert_lacks(login.html(), "oidc-failed");

    for (query, message) in [
        ("Your%20session%20ended.%20Sign%20in%20again%20at%20elsewhere.example", "elsewhere.example"),
        ("constructor", "constructor"),
        ("__proto__", "__proto__"),
    ] {
        let login = site.get(&format!("/login?message={query}")).await;
        let dashboard = site.get(&format!("/dashboard?message={query}")).by(OWNER).await;
        for page in [login, dashboard] {
            assert_lacks(page.html(), message);
            assert_lacks(page.html(), "error-message");
        }
    }
}

#[tokio::test]
async fn single_sign_on_says_when_it_is_not_configured() {
    let site = site().await;
    for route in ["/auth/oidc/login", "/auth/oidc/callback?code=code&state=state"] {
        let page = site.get(route).await;
        assert_redirect(&page, "/login", &[("bypass_oidc", "true"), ("message", "oidc-not-configured")]);
    }
}

#[tokio::test]
async fn signed_in_pages_keep_the_session_and_explain_a_locked_database() {
    let site = site().await;
    let locked = site.locked();
    for route in ["/subs", "/users/1/edit"] {
        let page = site.get(route).by(OWNER).await;
        assert_redirect(&page, "/login", &[("message", "database-error")]);
        assert_eq!(page.session(), None);
    }
    assert_has(site.get("/login").by(OWNER).await.html(), "Database error.");
    let api = site.get("/api/v1/whoami").header("x-api-key", "reddont_locked").await;
    assert_eq!(api.status, 500);
    assert_eq!(api.json(), json!({ "error": "internal_error", "message": "Failed to validate API key." }));
    drop(locked);
    assert_eq!(site.get("/subs").by(OWNER).await.status, 200);
}

#[tokio::test]
async fn settings_report_a_failed_save_and_keep_the_saved_values() {
    let site = site().await;
    site.post("/api-key/regenerate", &[]).by(READER).await;
    let before = site.user(READER);
    let failing = site.failing("UPDATE", "users");
    for (route, message) in [
        ("/api-key/regenerate", "api-key-regenerate-failed"),
        ("/api-key/revoke", "api-key-revoke-failed"),
        ("/update-preferences", "preferences-failed"),
    ] {
        let page = site.post(route, &[("themePreference", "dark")]).by(READER).await;
        assert_redirect(&page, "/dashboard", &[("message", message)]);
    }
    drop(failing);
    assert_eq!(site.user(READER), before);
}

#[tokio::test]
async fn invites_and_registration_report_failures_and_leave_invites_unchanged() {
    let site = site().await;
    let (id, token) = invite(&site, OWNER).await;

    let failing = site.failing("INSERT", "invites");
    assert_eq!(site.post("/create-invite", &[]).by(OWNER).await.text(), "failed to create invite");
    drop(failing);
    let failing = site.failing("DELETE", "invites");
    let refused = site.post(&format!("/delete-invite/{id}"), &[]).by(OWNER).await;
    assert_eq!(refused.text(), "failed to delete invite");
    drop(failing);
    let failing = site.failing("UPDATE", "invites");
    let refused = site.post(&format!("/register?token={token}"), &NEWCOMER).await;
    assert_has(refused.text(), "error registering user, try again later");
    drop(failing);

    assert_eq!(site.number("SELECT COUNT(*) FROM invites WHERE usedAt IS NULL"), 1);
    assert_eq!(site.find("newcomer"), None);
}

#[tokio::test]
async fn header_sign_in_reports_an_account_it_could_not_create() {
    let site = site().await;
    let failing = site.failing("INSERT", "users");
    let page = site.get("/login").header("remote-user", "unsaved").await;
    assert_has(page.html(), "Error creating account, please try again.");
    assert_eq!(page.session(), None);
    drop(failing);
    assert_eq!(site.find("unsaved"), None);
}

/// Secure cookies, the default for HTTPS, with header sign-in on and no
/// REVERSE_PROXY_WHITELIST.
async fn secure_site() -> Site {
    let site = Site::start(&[("REDDONT_DISABLE_SSL", "false"), ("REMOTE_HEADER_LOGIN", "true")], no_reddit).await;
    site.add_user("owner", true);
    site
}

#[tokio::test]
async fn secure_cookies_are_for_this_host_only_over_https_and_the_whole_site() {
    let site = secure_site().await;
    let page = site.get("/login").cookies("").await.cookies();
    assert!(!page.contains_key("csrf_token"));
    let csrf = &page["__Host-csrf_token"];
    csrf.assert_attributes(&["path=/", "httponly", "secure", "samesite=strict"]);

    let signed_in = site.post("/login", &OWNER_LOGIN).await;
    assert_eq!(signed_in.goes_to(), "/");
    let cookies = signed_in.cookies();
    assert!(!cookies.contains_key("auth_token"));
    let session = &cookies["__Host-auth_token"];
    assert_eq!(claims(&session.value)["username"], "owner");
    assert!(!csrf.has_domain() && !session.has_domain());
    // Lax, so a page opened from another site (an OIDC provider's redirect home
    // among them) arrives signed in. The CSRF cookie every POST needs stays
    // Strict.
    session.assert_attributes(&["path=/", "httponly", "secure", "samesite=lax"]);

    assert_eq!(site.get("/logout").by(OWNER).await.cookies()["__Host-auth_token"].value, "");
}

#[tokio::test]
async fn secure_cookies_ignore_bare_names_which_another_subdomain_could_have_set() {
    let site = secure_site().await;
    let token = session(json!({ "id": OWNER }));
    assert_eq!(site.get("/subs").by(OWNER).await.status, 200);
    let bare = site.get("/subs").cookies(&format!("auth_token={token}")).await;
    assert_eq!(bare.redirect().0, "/login");

    let cookies = format!("__Host-auth_token={token}; csrf_token={CSRF}");
    let planted = site.post("/update-preferences", &[("themePreference", "dark")]).cookies(&cookies).await;
    assert_eq!((planted.status, planted.text()), (403, "Invalid CSRF token"));
}

#[tokio::test]
async fn forwarded_addresses_without_a_whitelist_count_only_from_a_private_network() {
    let site = secure_site().await;
    let fail_from = async |peer: &str, forwarded_for: &str| {
        let request = site.post("/login", &[("username", "nobody"), ("password", "wrong")]);
        let page = request.header("x-test-peer", peer).header("x-forwarded-for", forwarded_for).await;
        assert_eq!(page.status, 200);
    };
    fail_from("172.18.0.2", "198.51.100.9").await;
    assert_has(&site.log(), r#"Failed sign-in for user "nobody" from 198.51.100.9"#);
    fail_from("203.0.113.20", "198.51.100.10").await;
    assert_has(&site.log(), r#"Failed sign-in for user "nobody" from 203.0.113.20"#);
    assert_lacks(&site.log(), "198.51.100.10");
}
