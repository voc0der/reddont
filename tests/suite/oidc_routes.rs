//! Signing in through an OpenID provider, and keeping its tokens fresh.
use crate::identity_provider::{
    ISSUER, PROVIDER, authorization_code, client_authentication, pkce_challenge, provider, provider_accepting,
};
use crate::site::{Page, Site, claims, session};
use crate::support::{assert_has, merge, now, pairs};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use reddont::crypto::random_bytes;
use reddont::db::User;
use serde_json::{Value, json};

const IN_FLIGHT: [&str; 4] = ["oidc_state", "oidc_nonce", "oidc_verifier", "oidc_redirect"];

async fn site_with(changes: &[(&str, &str)]) -> Site {
    Site::start(&[&PROVIDER[..], &[("OIDC_ALLOWED_GROUPS", "readers")], changes].concat(), provider()).await
}

async fn site() -> Site {
    site_with(&[]).await
}

/// How a browser comes back from the provider.
struct Callback {
    redirect: &'static str,
    state: Option<&'static str>,
    challenge: Option<&'static str>,
    /// Changes the cookies the sign-in started with.
    cookies: fn(String) -> String,
}

const USUAL: Callback = Callback { redirect: "/", state: None, challenge: None, cookies: |cookies| cookies };

/// Starts a sign-in, lets the provider answer, and returns the callback's page.
async fn come_back(site: &Site, answer: Value, callback: Callback) -> Page {
    let redirect = percent_encoding::utf8_percent_encode(callback.redirect, percent_encoding::NON_ALPHANUMERIC);
    let start = site.get(&format!("/auth/oidc/login?redirect={redirect}")).await;
    let asked = start.redirect().1;
    let challenge = callback.challenge.unwrap_or(&asked["code_challenge"]);
    let code = authorization_code(&merge(json!({ "nonce": asked["nonce"], "codeChallenge": challenge }), answer));
    let state = callback.state.unwrap_or(&asked["state"]);
    let cookies = start.cookies().into_iter().map(|(name, cookie)| format!("{name}={}", cookie.value));
    let cookies = (callback.cookies)(cookies.collect::<Vec<_>>().join("; "));
    site.get(&format!("/auth/oidc/callback?code={code}&state={state}")).cookies(&cookies).await
}

async fn sign_in(site: &Site, answer: Value) -> Page {
    come_back(site, answer, USUAL).await
}

/// Signs in as `sub`, called `name`, in these groups.
async fn sign_in_as(site: &Site, sub: &str, name: &str, groups: &[&str]) -> Page {
    sign_in(site, json!({ "claims": { "sub": sub, "preferred_username": name, "groups": groups } })).await
}

/// The message a failed sign-in shows on the page to sign in manually.
#[track_caller]
fn login_message(page: &Page) -> String {
    let (path, query) = page.redirect();
    assert_eq!((path.as_str(), query["bypass_oidc"].as_str()), ("/login", "true"));
    assert!(page.session().is_none());
    query["message"].clone()
}

fn account(site: &Site, sub: &str) -> Option<User> {
    let id = site.db.query_row("SELECT id FROM users WHERE oidc_sub = ?", [sub], |row| row.get(0));
    id.ok().map(|id| site.user(id))
}

/// The groups the account came with last, as stored.
fn groups(site: &Site, sub: &str) -> String {
    site.db.query_row("SELECT groups FROM users WHERE oidc_sub = ?", [sub], |row| row.get(0)).unwrap()
}

fn is_admin(site: &Site, sub: &str) -> bool {
    account(site, sub).unwrap().is_admin
}

#[tokio::test]
async fn sign_in_goes_to_the_provider_with_pkce_and_short_lived_cookies() {
    let site = site().await;
    let login = site.get("/login?redirect=%2Fr%2Ftest%3Fsort%3Dnew").await;
    assert_eq!(login.goes_to(), "/auth/oidc/login?redirect=%2Fr%2Ftest%3Fsort%3Dnew");

    let start = site.get(login.goes_to()).await;
    let ((address, asked), cookies) = (start.redirect(), start.cookies());
    assert_eq!(address, "https://idp.test/authorize");
    for name in IN_FLIGHT {
        cookies[name].assert_attributes(&["max-age=600", "path=/auth/oidc", "httponly", "secure", "samesite=lax"]);
    }
    assert_eq!(cookies["oidc_state"].value, asked["state"]);
    assert_eq!(cookies["oidc_nonce"].value, asked["nonce"]);
    assert_eq!(pkce_challenge(&cookies["oidc_verifier"].value), asked["code_challenge"]);
    assert_eq!(cookies["oidc_redirect"].value, "%2Fr%2Ftest%3Fsort%3Dnew");
}

#[tokio::test]
async fn an_off_site_redirect_is_not_carried_through_the_provider() {
    let site = site().await;
    for redirect in ["%2F%2Felsewhere.example%2F", "https%3A%2F%2Felsewhere.example%2F", "%2F%5Celsewhere.example"] {
        let start = site.get(&format!("/auth/oidc/login?redirect={redirect}")).await;
        assert_eq!(start.cookies()["oidc_redirect"].value, "%2F", "{redirect}");
    }
}

#[tokio::test]
async fn the_first_account_is_an_admin_and_goes_to_the_page_it_asked_for() {
    let site = site().await;
    let claimed = json!({ "sub": "sub-first", "preferred_username": "first", "groups": ["readers"] });
    let answer = json!({ "claims": claimed, "refreshToken": "rotate-1" });
    let page = come_back(&site, answer, Callback { redirect: "/r/test?sort=new", ..USUAL }).await;
    assert_eq!(page.goes_to(), "/r/test?sort=new");
    let cookies = page.cookies();
    for name in IN_FLIGHT {
        assert_eq!(cookies[name].value, "");
        cookies[name].assert_attributes(&["path=/auth/oidc"]);
    }

    let user = account(&site, "sub-first").unwrap();
    assert!(user.username == "first" && user.is_admin);
    assert_eq!(groups(&site, "sub-first"), r#"["readers"]"#);
    assert!(!user.oidc_refresh_token.unwrap().contains("rotate-1"));
    let expires = user.oidc_token_expires_at.unwrap() - now();
    assert!((3500..3700).contains(&expires));
    let token = page.session().unwrap();
    let session = claims(&token);
    assert_eq!((&session["id"], &session["username"]), (&json!(user.id), &json!("first")));

    let dashboard = site.get("/dashboard").with_session(&token).await;
    assert_has(dashboard.html(), "<span>first</span>");
    assert_has(dashboard.html(), "<h2>invites</h2>");
}

#[tokio::test]
async fn later_accounts_are_admins_only_when_their_groups_say_so() {
    let site = site().await;
    site.add_user("owner", true);
    let reader =
        json!({ "sub": "sub-reader", "email": "reader@example.com", "email_verified": true, "groups": ["readers"] });
    sign_in(&site, json!({ "claims": reader })).await;
    sign_in_as(&site, "sub-boss", "boss", &["readers", "admin"]).await;

    assert_eq!(account(&site, "sub-reader").unwrap().username, "reader@example.com");
    assert!(!is_admin(&site, "sub-reader") && is_admin(&site, "sub-boss"));
    assert_eq!(groups(&site, "sub-boss"), r#"["readers","admin"]"#);
}

#[tokio::test]
async fn accounts_outside_the_allowed_groups_are_turned_away() {
    let site = site().await;
    let page = sign_in_as(&site, "sub-guest", "guest", &["guests"]).await;
    assert_eq!(login_message(&page), "oidc-group-missing");
    assert!(account(&site, "sub-guest").is_none());
}

#[tokio::test]
async fn an_account_is_linked_by_its_username_to_the_first_identity_only() {
    let site = site().await;
    site.add_user("owner", true);
    let id = site.add_user("linked", false);
    let page = sign_in_as(&site, "sub-linked", "linked", &["readers"]).await;
    let linked = account(&site, "sub-linked").unwrap();
    assert!(linked.id == id && linked.username == "linked" && !linked.is_admin);
    assert_eq!(claims(&page.session().unwrap())["id"], id);

    let page = sign_in_as(&site, "sub-impostor", "linked", &["readers", "admin"]).await;
    assert_eq!(login_message(&page), "oidc-name-taken");
    assert_eq!(account(&site, "sub-linked").unwrap().id, id);
    assert!(account(&site, "sub-impostor").is_none());
}

#[tokio::test]
async fn an_email_links_an_account_only_once_the_provider_has_verified_it() {
    let site = site().await;
    let id = site.add_user("mail@example.com", false);
    let email = json!({ "sub": "sub-typed", "email": "mail@example.com", "groups": ["readers"] });
    let unverified = sign_in(&site, json!({ "claims": email })).await;
    assert_ne!(claims(&unverified.session().unwrap())["id"], id);
    assert_eq!(account(&site, "sub-typed").unwrap().username, "sub-typed");

    let email = merge(email, json!({ "sub": "sub-mail", "email_verified": true }));
    let verified = sign_in(&site, json!({ "claims": email })).await;
    assert_eq!(claims(&verified.session().unwrap())["id"], id);
    let linked = account(&site, "sub-mail").unwrap();
    assert_eq!((linked.id, linked.username.as_str()), (id, "mail@example.com"));
}

#[tokio::test]
async fn a_returning_accounts_groups_and_refresh_token_are_updated() {
    let site = site().await;
    site.add_user("owner", true);
    sign_in_as(&site, "sub-reader", "reader", &["readers"]).await;
    let before = account(&site, "sub-reader").unwrap();
    assert!(before.oidc_refresh_token.is_none());

    let claimed = json!({ "sub": "sub-reader", "preferred_username": "reader", "groups": ["readers", "admin"] });
    sign_in(&site, json!({ "claims": claimed, "refreshToken": "keep-1" })).await;
    let updated = account(&site, "sub-reader").unwrap();
    assert!(updated.id == before.id && updated.is_admin && updated.oidc_refresh_token.is_some());
    assert_eq!(groups(&site, "sub-reader"), r#"["readers","admin"]"#);

    // A sign-in that brings no refresh token leaves the stored one.
    sign_in_as(&site, "sub-reader", "reader", &["readers"]).await;
    let after = account(&site, "sub-reader").unwrap();
    assert!(!after.is_admin);
    assert_eq!(after.oidc_refresh_token, updated.oidc_refresh_token);
}

#[tokio::test]
async fn a_failed_callback_goes_back_to_the_manual_login_form() {
    let site = site().await;
    let answer = json!({ "claims": { "sub": "sub-first", "preferred_username": "first", "groups": ["readers"] } });
    for (callback, message) in [
        (Callback { cookies: |_| String::new(), ..USUAL }, "oidc-session-expired"),
        (Callback { state: Some("forged"), ..USUAL }, "oidc-failed"),
        (Callback { challenge: Some("forged"), ..USUAL }, "oidc-failed"),
    ] {
        assert_eq!(login_message(&come_back(&site, answer.clone(), callback).await), message);
    }
    assert!(account(&site, "sub-first").is_none());
}

#[tokio::test]
async fn manual_login_stays_available() {
    let page = site().await.get("/login?bypass_oidc=true&redirect=%2Fsubs").await;
    for part in [
        r#"action="/auth/oidc/login?redirect=%2Fsubs""#,
        "back to SSO login",
        r#"action="/login?redirect=%2Fsubs" method="post""#,
    ] {
        assert_has(page.html(), part);
    }
}

fn expire_soon(site: &Site) {
    site.run("UPDATE users SET oidc_token_expires_at = unixepoch() + 60", []);
}

/// The refresh tokens the provider was sent.
fn refreshes(site: &Site) -> Vec<String> {
    let forms = site.web.sent().into_iter().map(|sent| pairs(&sent.body));
    forms
        .filter(|form| form.get("grant_type").is_some_and(|kind| kind == "refresh_token"))
        .map(|mut form| form.remove("refresh_token").unwrap())
        .collect()
}

/// A site with an admin who came with this refresh token.
async fn site_with_token(refresh_token: &str) -> (Site, i64) {
    let site = site().await;
    let claimed = json!({ "sub": "sub-first", "preferred_username": "first", "groups": ["readers"] });
    sign_in(&site, json!({ "claims": claimed, "refreshToken": refresh_token })).await;
    let id = account(&site, "sub-first").unwrap().id;
    (site, id)
}

#[tokio::test]
async fn a_token_close_to_expiry_is_renewed_and_the_rotated_refresh_token_kept() {
    let (site, id) = site_with_token("rotate-1").await;
    site.get("/dashboard").by(id).await.html();
    assert!(refreshes(&site).is_empty());

    expire_soon(&site);
    site.get("/dashboard").by(id).await.html();
    assert_eq!(refreshes(&site), ["rotate-1"]);
    assert!(site.user(id).oidc_token_expires_at.unwrap() > now() + 3000);

    // Admin pages refresh too, and present the rotated token.
    expire_soon(&site);
    site.get(&format!("/users/{id}/edit")).by(id).await.html();
    assert_eq!(refreshes(&site), ["rotate-1", "rotate-2"]);
}

#[tokio::test]
async fn a_refresh_token_the_provider_does_not_rotate_is_kept() {
    let (site, id) = site_with_token("keep-1").await;
    for _ in 0..2 {
        expire_soon(&site);
        site.get("/dashboard").by(id).await.html();
    }
    assert_eq!(refreshes(&site), ["keep-1", "keep-1"]);
}

#[tokio::test]
async fn the_session_goes_on_when_a_refresh_cannot_happen() {
    let (site, id) = site_with_token("revoked").await;
    expire_soon(&site);
    site.get("/dashboard").by(id).await.html();
    assert_eq!(refreshes(&site), ["revoked"]);
    assert!(site.user(id).oidc_token_expires_at.unwrap() < now() + 300);

    // Unreadable stored tokens and accounts without one are not sent to the
    // provider. The last is sealed, but under a key reddont no longer has.
    let part = |bytes: &[u8]| STANDARD.encode(bytes);
    let lost_key = [part(&random_bytes::<12>()), part(&random_bytes::<16>()), part(&random_bytes::<32>())].join(".");
    for stored in [Some("not-sealed"), Some("a.b.c"), None, Some(&lost_key)] {
        site.run("UPDATE users SET oidc_refresh_token = ?", [stored]);
        for route in ["/dashboard", &format!("/users/{id}/edit")] {
            site.get(route).by(id).await.html();
        }
    }
    assert_eq!(refreshes(&site), ["revoked"]);
}

#[tokio::test]
async fn another_client_authentication_method_signs_in_and_refreshes() {
    let settings = [&PROVIDER[..], &[("OIDC_CLIENT_AUTH_METHOD", "client_secret_basic")]].concat();
    let site = Site::start(&settings, provider_accepting(&["client_secret_basic"])).await;
    let claimed = json!({ "sub": "sub-basic", "preferred_username": "basic" });
    let answer = json!({ "claims": claimed, "refreshToken": "rotate-1", "expiresIn": 60 });
    let page = sign_in(&site, answer).await;
    assert_eq!(page.goes_to(), "/");
    // The token is close to expiry, so the next page refreshes it.
    site.get("/dashboard").with_session(&page.session().unwrap()).await.html();
    let tokens = site.web.sent().into_iter().filter(|sent| sent.url.path() == "/token");
    let used: Vec<_> = tokens
        .map(|sent| {
            let mut form = pairs(&sent.body);
            assert!(!form.contains_key("client_secret"));
            (form.remove("grant_type").unwrap(), client_authentication(&sent))
        })
        .collect();
    let method = "client_secret_basic";
    assert_eq!(used, [("authorization_code".to_string(), method), ("refresh_token".to_string(), method)]);
}

#[tokio::test]
async fn over_https_a_sign_in_under_way_is_kept_in_host_cookies_for_the_whole_site() {
    let site = site_with(&[("REDDONT_DISABLE_SSL", "false")]).await;
    let cookies = site.get("/auth/oidc/login?redirect=%2Fsubs").await.cookies();
    for name in IN_FLIGHT {
        assert!(!cookies.contains_key(name));
        let attributes = ["max-age=600", "path=/", "httponly", "secure", "samesite=lax"];
        cookies[&format!("__Host-{name}")].assert_attributes(&attributes);
    }

    let answer = json!({ "claims": { "sub": "sub-secure", "preferred_username": "secure", "groups": ["readers"] } });
    let page = come_back(&site, answer.clone(), Callback { redirect: "/subs", ..USUAL }).await;
    assert_eq!(page.goes_to(), "/subs");
    let cookies = page.cookies();
    assert_eq!(claims(&cookies["__Host-auth_token"].value)["username"], "secure");
    for name in IN_FLIGHT {
        let cookie = &cookies[&format!("__Host-{name}")];
        assert_eq!(cookie.value, "");
        cookie.assert_attributes(&["path=/", "secure"]);
    }

    // A sign-in under way in cookies without the prefix isn't one.
    let bare = Callback { cookies: |cookies| cookies.replace("__Host-", ""), ..USUAL };
    let page = come_back(&site, answer, bare).await;
    assert_eq!(login_message(&page), "oidc-session-expired");
    assert!(!page.cookies().contains_key("__Host-auth_token"));
}

#[tokio::test]
async fn a_provider_that_cannot_start_a_sign_in_leaves_the_other_ways() {
    let site = site_with(&[("OIDC_ISSUER_URL", &format!("{ISSUER}/incomplete"))]).await;
    let page = site.get("/auth/oidc/login?redirect=%2Fsubs").await;
    assert_eq!(login_message(&page), "oidc-start-failed");
    assert!(!page.cookies().contains_key("oidc_state"));
    let login = site.get(page.goes_to()).await;
    assert_has(login.html(), "Failed to start OIDC login");
    assert_has(login.html(), r#"name="password""#);
}

#[tokio::test]
async fn without_auto_registration_only_existing_accounts_sign_in() {
    let site = site_with(&[("OIDC_AUTO_REGISTER", "false")]).await;
    let page = sign_in_as(&site, "sub-new", "newcomer", &["readers"]).await;
    assert_eq!(login_message(&page), "oidc-not-registered");
    assert_eq!(site.number("SELECT COUNT(*) FROM users"), 0);

    let id = site.add_user("member", false);
    let page = sign_in_as(&site, "sub-member", "member", &["readers"]).await;
    assert_eq!(page.goes_to(), "/");
    assert_eq!(account(&site, "sub-member").unwrap().id, id);
    assert!(site.get("/dashboard").with_session(&session(json!({ "id": id }))).await.status == 200);
}
