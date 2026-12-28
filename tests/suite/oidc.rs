//! Single sign-on with OpenID Connect.
use crate::identity_provider::{
    PROVIDER, authorization_code, client_authentication, pkce_challenge, provider, provider_accepting,
};
use crate::support::{assert_has, assert_lacks, logged, map, now, pairs, set_env};
use crate::web::{Reply, Web};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use reddont::crypto::{sha256, sign_token};
use reddont::oidc::{
    Oidc, TokenSet, groups_from_claims, is_admin_from_claims, is_allowed_by_groups, username_from_claims,
};
use reddont::upstream::Upstream;
use serde_json::{Value, json};

/// The provider's settings with these changed.
fn configure(changes: &[(&str, &str)]) {
    set_env(&[&PROVIDER, changes].concat());
}

async fn initialize(key: &str) -> Oidc {
    Oidc::initialize(Upstream::new(true), key).await
}

fn paths(web: &Web) -> Vec<String> {
    web.sent().iter().map(|sent| sent.url.path().to_string()).collect()
}

/// The provider, and a reddont that can sign in with it.
async fn ready() -> (Web, Oidc) {
    let web = Web::start(provider()).await;
    configure(&[]);
    let oidc = initialize("jwt-key").await;
    assert!(oidc.is_enabled());
    (web, oidc)
}

type Answer = Result<(TokenSet, Value), String>;

/// Signs in, with the provider answering `answer`. `forge` changes what the
/// callback presents.
async fn sign_in_with(oidc: &Oidc, answer: Value, forge: &[(&str, &str)]) -> Answer {
    let start = oidc.start().unwrap();
    let challenge = pairs(start.authorization_url.split_once('?').unwrap().1).remove("code_challenge");
    let usual = json!({ "nonce": start.nonce, "codeChallenge": challenge, "claims": { "sub": "user-1" } });
    let mut details = crate::support::merge(usual, answer);
    // Null leaves a field out, but for the ones that may be null.
    details.as_object_mut().unwrap().retain(|name, value| name == "expiresIn" || !value.is_null());
    let forged = |name: &str, usual: &str| {
        forge.iter().find(|(forged, _)| *forged == name).map_or(usual, |(_, value)| value).to_string()
    };
    let query = map(&[("code", &authorization_code(&details)), ("state", &forged("state", &start.state))]);
    let query = query.into_iter().map(|(name, value)| (name, json!(value))).collect::<serde_json::Map<_, _>>();
    finish(
        oidc,
        Value::Object(query),
        &start.state,
        &forged("nonce", &start.nonce),
        &forged("verifier", &start.code_verifier),
    )
    .await
}

async fn finish(oidc: &Oidc, query: Value, state: &str, nonce: &str, verifier: &str) -> Answer {
    oidc.finish(&query, state, nonce, verifier).await.map_err(|error| error.to_string())
}

async fn sign_in(oidc: &Oidc, answer: Value) -> Answer {
    sign_in_with(oidc, answer, &[]).await
}

#[tokio::test]
async fn stays_off_unless_switched_on_and_fully_configured() {
    let web = Web::start(provider()).await;
    logged("info");
    for change in [("OIDC_ENABLED", "false"), ("OIDC_CLIENT_SECRET", " ")] {
        configure(&[change]);
        let oidc = initialize("jwt-key").await;
        assert!(!oidc.is_enabled());
        assert_eq!(oidc.start().err().unwrap().to_string(), "OIDC not enabled");
        let any = reddont::api_auth::generate_key();
        let refused = finish(&oidc, json!({}), &any, &any, &any).await;
        assert_eq!(refused.err().unwrap(), "OIDC not enabled");
    }
    assert!(web.sent().is_empty());
}

#[tokio::test]
async fn a_failed_discovery_keeps_sign_in_off() {
    let web = Web::start(provider()).await;
    logged("error");
    configure(&[("OIDC_ISSUER_URL", "https://idp.test/missing")]);
    assert!(!initialize("jwt-key").await.is_enabled());
    assert_eq!(paths(&web), ["/missing/.well-known/openid-configuration"]);
    assert_eq!(logged("error").len(), 1);
}

#[tokio::test]
async fn the_provider_is_discovered_from_its_address_or_its_metadatas() {
    let web = Web::start(provider()).await;
    for change in [("OIDC_ENABLED", "yes"), ("OIDC_ISSUER_URL", "https://idp.test/.well-known/openid-configuration")] {
        web.forget();
        configure(&[change]);
        assert!(initialize("jwt-key").await.is_enabled());
        assert_eq!(paths(&web), ["/.well-known/openid-configuration"]);
    }
}

#[tokio::test]
async fn metadata_that_is_not_the_providers_own_is_refused() {
    let web = Web::start(provider()).await;
    logged("error");
    for (answer, reason) in [
        (json!({ "issuer": "https://evil.test" }), "discovered metadata issuer does not match the expected issuer"),
        (json!({}), "the provider's metadata has no issuer"),
        (json!(["https://idp.test"]), "the provider's answer is not a JSON object"),
    ] {
        web.answer(move |_| Reply::json(answer.clone()));
        configure(&[]);
        assert!(!initialize("jwt-key").await.is_enabled());
        assert_eq!(logged("error")[0][1]["message"], reason);
    }
    // Nor is it ever asked for over plain HTTP.
    web.forget();
    configure(&[("OIDC_ISSUER_URL", "http://idp.test")]);
    assert!(!initialize("jwt-key").await.is_enabled());
    assert_eq!(logged("error")[0][1]["message"], "only requests to HTTPS are allowed");
    assert!(web.sent().is_empty());
}

#[tokio::test]
async fn each_sign_in_has_a_fresh_state_nonce_and_pkce_challenge() {
    let (_web, oidc) = ready().await;
    let start = oidc.start().unwrap();
    let (address, query) = start.authorization_url.split_once('?').unwrap();
    assert_eq!(address, "https://idp.test/authorize");
    let expected = map(&[
        ("client_id", "reddont"),
        ("response_type", "code"),
        ("scope", "openid profile email"),
        ("redirect_uri", "https://reddont.test/auth/oidc/callback"),
        ("state", &start.state),
        ("nonce", &start.nonce),
        ("code_challenge", &pkce_challenge(&start.code_verifier)),
        ("code_challenge_method", "S256"),
    ]);
    assert_eq!(pairs(query), expected);

    let next = oidc.start().unwrap();
    assert!(next.state != start.state && next.nonce != start.nonce && next.code_verifier != start.code_verifier);

    configure(&[("OIDC_SCOPE", "openid groups offline_access")]);
    let next = oidc.start().unwrap();
    assert_eq!(pairs(next.authorization_url.split_once('?').unwrap().1)["scope"], "openid groups offline_access");
}

#[tokio::test]
async fn signing_in_fills_in_claims_the_id_token_leaves_out_from_userinfo() {
    let (web, oidc) = ready().await;
    let answer = json!({
        "claims": { "sub": "user-1", "preferred_username": "reader" },
        "userinfo": { "sub": "user-1", "email": "reader@example.com", "groups": ["readers", "admin"] },
        "refreshToken": "rotate-1",
    });
    let (tokens, claims) = sign_in(&oidc, answer).await.unwrap();
    for (name, value) in [
        ("sub", json!("user-1")),
        ("preferred_username", json!("reader")),
        ("email", json!("reader@example.com")),
        ("groups", json!(["readers", "admin"])),
    ] {
        assert_eq!(claims[name], value);
    }
    assert_eq!(tokens.refresh_token.as_deref(), Some("rotate-1"));
    let sent = web.sent().into_iter().find(|sent| sent.url.path() == "/token").unwrap();
    let form = pairs(&sent.body);
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["redirect_uri"], "https://reddont.test/auth/oidc/callback");
}

#[tokio::test]
async fn the_access_tokens_expiry_is_worked_out_from_what_the_provider_says() {
    let (_web, oidc) = ready().await;
    let expiry = async |answer: Value| sign_in(&oidc, answer).await.unwrap().0.expires_at;
    assert_eq!(expiry(json!({ "expiresAt": "1786217886" })).await, Some(1786217886));
    let now = now();
    let soon = expiry(json!({ "expiresIn": 300 })).await.unwrap();
    assert!((now + 300..now + 310).contains(&soon), "{soon}");
    assert_eq!(expiry(json!({ "expiresIn": null })).await, None);
}

#[tokio::test]
async fn userinfo_never_overrides_a_signed_claim_and_counts_only_for_the_same_subject() {
    let (_web, oidc) = ready().await;
    let signed =
        json!({ "sub": "user-1", "preferred_username": "reader", "email_verified": false, "groups": ["readers"] });
    let other = json!({ "sub": "user-1", "preferred_username": "owner", "email_verified": true, "groups": ["readers", "admin"] });
    for userinfo in [other, json!("fail"), json!({ "sub": "someone-else", "groups": ["admin"], "upn": "someone" })] {
        let (_, claims) = sign_in(&oidc, json!({ "claims": signed, "userinfo": userinfo })).await.unwrap();
        for name in ["sub", "preferred_username", "email_verified", "groups"] {
            assert_eq!(claims[name], signed[name]);
        }
        assert_eq!(claims.get("upn"), None);
    }
}

#[tokio::test]
async fn userinfo_can_be_a_token_from_the_provider_for_this_client() {
    let (_web, oidc) = ready().await;
    let token = |claims: Value| {
        let usual = json!({ "sub": "user-1", "groups": ["admin"] });
        sign_token(&crate::support::merge(usual, claims), b"userinfo-secret")
    };
    let header =
        |algorithm: &str| reddont::crypto::base64_url(format!(r#"{{"alg":"{algorithm}","typ":"JWT"}}"#).as_bytes());
    let another_algorithm = token(json!({})).replacen(&header("HS256"), &header("HS384"), 1);
    for (userinfo, is_used) in [
        (token(json!({})), true),
        (token(json!({ "iss": "https://idp.test", "aud": "reddont" })), true),
        (token(json!({ "iss": "https://evil.test" })), false),
        (token(json!({ "aud": "another-client" })), false),
        (another_algorithm, false),
    ] {
        let (_, claims) = sign_in(&oidc, json!({ "userinfo": userinfo })).await.unwrap();
        assert_eq!(claims.get("groups"), is_used.then_some(&json!(["admin"])));
    }
}

#[tokio::test]
async fn what_the_token_endpoint_answers_is_reported() {
    let (web, oidc) = ready().await;
    for (answer, reason) in [
        (Reply::new(503, "Unavailable"), "the token endpoint answered with status 503"),
        (
            Reply::json(json!({ "error": "invalid_grant", "error_description": "Too late" })).status(400),
            "the token endpoint answered invalid_grant: Too late",
        ),
        (Reply::json(json!("token")), "the provider's answer is not a JSON object"),
    ] {
        web.answer(move |_| answer.clone());
        assert_eq!(sign_in(&oidc, json!({})).await.err().unwrap(), reason);
    }
}

#[tokio::test]
async fn a_callback_with_a_forged_state_nonce_or_verifier_is_rejected() {
    let (_web, oidc) = ready().await;
    for name in ["state", "nonce", "verifier"] {
        assert!(sign_in_with(&oidc, json!({}), &[(name, "forged")]).await.is_err(), "{name}");
    }
    assert!(sign_in(&oidc, json!({})).await.is_ok());
}

#[tokio::test]
async fn an_answer_that_does_not_say_who_signed_in_is_rejected() {
    let (_web, oidc) = ready().await;
    for (answer, reason) in [
        (json!({ "claims": null }), "the token response has no ID token"),
        (json!({ "nonce": null }), "the ID token has no nonce claim"),
        (json!({ "claims": { "sub": "" } }), "OIDC provider did not return sub claim"),
    ] {
        assert_has(&sign_in(&oidc, answer).await.err().unwrap(), reason);
    }
}

/// Signs in with a client registered for one way to prove itself, and returns
/// the way it used, the secret it sent and what was warned about.
async fn sign_in_as(setting: Option<&str>, registered: &'static [&'static str]) -> (Answer, Vec<String>, Vec<Value>) {
    let web = Web::start(provider_accepting(registered)).await;
    configure(&setting.map(|method| ("OIDC_CLIENT_AUTH_METHOD", method)).into_iter().collect::<Vec<_>>());
    logged("warn");
    let oidc = initialize("jwt-key").await;
    assert!(oidc.is_enabled());
    let warnings = logged("warn");
    let answer = sign_in(&oidc, json!({})).await;
    let tokens = web.sent().into_iter().filter(|sent| sent.url.path() == "/token");
    let used = tokens
        .map(|sent| {
            // The secret itself goes out only with the one method that posts it.
            let is_posted = client_authentication(&sent) == "client_secret_post";
            assert_eq!(
                pairs(&sent.body).get("client_secret").is_some_and(|secret| secret == "client-secret"),
                is_posted
            );
            client_authentication(&sent).to_string()
        })
        .collect();
    (answer, used, warnings)
}

#[tokio::test]
async fn the_client_proves_itself_in_the_way_the_setting_says() {
    for (setting, method) in [
        (None, "client_secret_post"),
        (Some(""), "client_secret_post"),
        (Some("client_secret_post"), "client_secret_post"),
        (Some("client_secret_basic"), "client_secret_basic"),
        (Some(" Client_Secret_Basic "), "client_secret_basic"),
        (Some("client_secret_jwt"), "client_secret_jwt"),
        (Some("none"), "none"),
    ] {
        let registered: &'static [&'static str] = Box::leak(Box::new([method]));
        let (answer, used, warnings) = sign_in_as(setting, registered).await;
        assert_eq!(answer.unwrap().1["sub"], "user-1");
        assert_eq!((used, warnings), (vec![method.to_string()], vec![]), "{setting:?}");
    }
}

#[tokio::test]
async fn an_unusable_client_method_keeps_the_default_and_says_why() {
    for (setting, reason) in [
        ("private_key_jwt", "reddont has no setting for a private key"),
        ("client_secret_typo", "isn't a method reddont knows"),
        ("constructor", "isn't a method reddont knows"),
    ] {
        let (answer, used, warnings) = sign_in_as(Some(setting), &["client_secret_post"]).await;
        assert!(answer.is_ok());
        assert_eq!((used, warnings.len()), (vec!["client_secret_post".to_string()], 1));
        let warning = warnings[0][0].as_str().unwrap();
        assert_has(warning, reason);
        assert_has(warning, "client_secret_post, client_secret_basic, client_secret_jwt, none");
    }
}

#[tokio::test]
async fn a_client_method_the_provider_does_not_list_is_warned_about() {
    let (answer, _, warnings) = sign_in_as(Some("client_secret_basic"), &["client_secret_post"]).await;
    assert!(answer.is_err());
    let warning = "The OIDC provider doesn't list client_secret_basic among the ways a client can sign in to its token endpoint (client_secret_post), so signing in may fail. Set OIDC_CLIENT_AUTH_METHOD to the one your client is registered for.";
    assert_eq!(warnings, [json!([warning])]);

    // A provider that lists none could take any.
    let web = Web::start(provider()).await;
    web.answer(|_| {
        let metadata = ["authorization", "token"]
            .map(|name| (format!("{name}_endpoint"), json!(format!("https://idp.test/{name}"))));
        let issuer = ("issuer".to_string(), json!("https://idp.test"));
        Reply::json(Value::Object(metadata.into_iter().chain([issuer]).collect()))
    });
    configure(&[]);
    assert!(initialize("jwt-key").await.is_enabled());
    assert!(logged("warn").is_empty());
}

#[test]
fn groups_come_from_arrays_comma_separated_text_and_nested_paths() {
    for (claim, claims, expected) in [
        ("", json!({ "groups": ["readers", " admin ", ""] }), vec!["readers", "admin"]),
        ("", json!({ "groups": "readers, admin,," }), vec!["readers", "admin"]),
        ("", json!({}), vec![]),
        ("realm_access.roles", json!({ "realm_access": { "roles": ["readers"] } }), vec!["readers"]),
        ("realm_access.roles", json!({}), vec![]),
        ("resource_access", json!({ "resource_access": { "roles": ["editors"] } }), vec!["editors"]),
        ("resource_access", json!({ "resource_access": { "groups": ["staff"] } }), vec!["staff"]),
        ("resource_access", json!({ "resource_access": 7 }), vec!["7"]),
        ("teams[1].name", json!({ "teams": [{ "name": "a" }, { "name": "b" }] }), vec!["b"]),
        ("teams[1].name", json!({ "teams": [{ "name": "a" }] }), vec![]),
        ("teams[1].name", json!({ "teams": { "name": "a" } }), vec![]),
        ("teams[first]", json!({ "teams": ["a"] }), vec![]),
    ] {
        set_env(&[("OIDC_GROUP_CLAIM", claim)]);
        assert_eq!(groups_from_claims(&claims), expected, "{claim} {claims}");
    }
    // Without a group claim, the admin claim's.
    set_env(&[("OIDC_ADMIN_CLAIM", "roles")]);
    assert_eq!(groups_from_claims(&json!({ "roles": ["owner"], "groups": ["readers"] })), ["owner"]);
}

#[test]
fn everyone_is_allowed_without_a_group_list_and_groups_compare_in_any_case() {
    let is_allowed =
        |groups: &[&str]| is_allowed_by_groups(&groups.iter().map(|group| group.to_string()).collect::<Vec<_>>());
    set_env(&[]);
    assert!(is_allowed(&[]));
    set_env(&[("OIDC_ALLOWED_GROUPS", " , ")]);
    assert!(is_allowed(&[]));
    set_env(&[("OIDC_ALLOWED_GROUPS", "Readers, Staff")]);
    assert!(is_allowed(&["readers"]));
    assert!(!is_allowed(&["guests"]) && !is_allowed(&[]));
}

#[test]
fn admins_are_known_by_their_groups_or_a_separate_claim() {
    set_env(&[]);
    assert!(is_admin_from_claims(&json!({ "groups": ["Admin"] }), &["Admin".into()]));
    assert!(!is_admin_from_claims(&json!({ "groups": ["readers"] }), &["readers".into()]));
    set_env(&[("OIDC_ADMIN_CLAIM", "roles"), ("OIDC_ADMIN_VALUE", "Owner")]);
    assert!(is_admin_from_claims(&json!({ "roles": "viewer,owner" }), &[]));
    assert!(!is_admin_from_claims(&json!({ "roles": ["viewer"] }), &["admin".into()]));
}

#[test]
fn accounts_are_named_by_the_most_specific_claim_and_a_verified_email_only() {
    let name = |claims: Value| username_from_claims(&claims).unwrap();
    let mut claims =
        json!({ "sub": "s", "name": "n", "upn": "u", "email": "e", "email_verified": true, "preferred_username": "p" });
    for (claim, expected) in [("preferred_username", "p"), ("email", "e"), ("upn", "u"), ("sub", "s")] {
        assert_eq!(name(claims.clone()), expected);
        claims.as_object_mut().unwrap().remove(claim);
    }
    for verified in [json!(true), json!("true"), json!(" TRUE ")] {
        assert_eq!(name(json!({ "sub": "s", "email": "e", "email_verified": verified })), "e");
    }
    for verified in [Value::Null, json!(false), json!("false"), json!("yes"), json!(1)] {
        assert_eq!(name(json!({ "sub": "s", "email": "e", "email_verified": verified })), "s");
    }
    // Never by display name, or a claim that isn't text.
    assert_eq!(name(json!({ "sub": "s", "name": "owner" })), "s");
    assert_eq!(name(json!({ "sub": "s", "preferred_username": { "name": "owner" } })), "s");
    assert_eq!(name(json!({ "sub": "s", "preferred_username": "  " })), "s");
    assert_eq!(name(json!({ "sub": "s", "preferred_username": " reader " })), "reader");
}

#[tokio::test]
async fn refresh_tokens_are_sealed_under_a_key_from_the_session_key() {
    let (_web, oidc) = ready().await;
    let sealed = oidc.encrypt("refresh-secret");
    let parts: Vec<&str> = sealed.split('.').collect();
    let [iv, tag, text] = parts[..] else { panic!("{sealed}") };
    assert_lacks(&sealed, "refresh-secret");
    assert_ne!(oidc.encrypt("refresh-secret"), sealed);
    let open = |oidc: &Oidc, stored: &str| oidc.decrypt(stored).ok();
    assert_eq!(open(&oidc, &sealed), Some(Some("refresh-secret".into())));

    let mut altered = STANDARD.decode(text).unwrap();
    altered[0] ^= 1;
    assert_eq!(open(&oidc, &format!("{iv}.{tag}.{}", STANDARD.encode(altered))), None);
    // A tag cut short is refused, though GCM alone would check only the bytes given.
    let short = STANDARD.encode(&STANDARD.decode(tag).unwrap()[..4]);
    assert_eq!(open(&oidc, &format!("{iv}.{short}.{text}")), Some(None));
    assert_eq!(open(&oidc, "plain-refresh-token"), Some(None));

    // The same key opens it after a restart; another can't.
    assert_eq!(open(&initialize("jwt-key").await, &sealed), Some(Some("refresh-secret".into())));
    assert_eq!(open(&initialize("another-key").await, &sealed), None);
}

#[tokio::test]
async fn refresh_tokens_never_fall_back_to_a_fixed_key() {
    use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
    let _web = Web::start(provider()).await;
    configure(&[]);
    // What the old fixed fallback key would have sealed.
    let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &sha256(b"reddont-default-key")).unwrap());
    let iv: [u8; 12] = reddont::crypto::random_bytes();
    let mut text = b"refresh-secret".to_vec();
    let tag = key.seal_in_place_separate_tag(Nonce::assume_unique_for_key(iv), Aad::empty(), &mut text).unwrap();
    let forged = [&iv[..], tag.as_ref(), &text].map(|part| STANDARD.encode(part)).join(".");

    for key in ["", "   "] {
        let oidc = initialize(key).await;
        assert!(oidc.decrypt(&forged).is_err());
        assert_eq!(oidc.decrypt(&oidc.encrypt("refresh-secret")).ok().unwrap().as_deref(), Some("refresh-secret"));
    }
}
