//! The Reddit credentials readers paste and save, and the order they're used in.
use crate::support::{TempDir, set_env};
use crate::web::{Reply, Sent, Web};
use reddont::db::{Db, User};
use reddont::geddit::Geddit;
use reddont::reddit_auth::{
    Access, Credential, Way, app_status, credential_status, describe_plan, normalize_input, normalize_primary,
    read_stored, serialize,
};
use reddont::reddit_oauth::{instance_app_id, is_instance_app_on, normalize_app_id};
use reddont::upstream::Upstream;
use serde_json::{Value, json};

/// What pasted text becomes, as the headers' JSON.
fn read(input: &str, kind: &str) -> Value {
    normalize_input(input, kind).unwrap().map_or(Value::Null, |credential| credential.to_json())
}

#[track_caller]
fn assert_refused(input: &str, kind: &str, reason: &str) {
    let refusal = normalize_input(input, kind).unwrap_err().to_string();
    assert!(refusal.contains(reason), "{input:?} is refused with {refusal:?}");
}

fn cookie(value: &str) -> Way {
    Way::Headers(Credential { authorization: None, cookie: Some(value.into()) })
}

fn app(id: &str) -> Way {
    Way::App(id.into())
}

#[test]
fn normalizes_bearer_authorization_headers() {
    let expected = json!({ "authorization": "Bearer abc123" });
    assert_eq!(read("Authorization: Bearer abc123", "auto"), expected);
    assert_eq!(read("abc123", "bearer"), expected);
    assert_eq!(read("Authorization: Bearer abc123", "bearer"), expected);
}

#[test]
fn normalizes_cookie_headers_and_devtools_style_cookie_lines() {
    let expected = json!({ "cookie": "reddit_session=abc; token_v2=def" });
    assert_eq!(read("Cookie: reddit_session=abc; token_v2=def", "auto"), expected);
    let lines = "redesign_out: \"true\"\nreddit_session: \"abc\"\ntoken_v2: \"def\"";
    assert_eq!(read(lines, "auto"), json!({ "cookie": "redesign_out=true; reddit_session=abc; token_v2=def" }));
}

#[test]
fn keeps_the_last_value_of_a_cookie_given_twice_in_its_first_place() {
    let twice = "Cookie: reddit_session=old; token_v2=def; reddit_session=new";
    assert_eq!(read(twice, "auto"), json!({ "cookie": "reddit_session=new; token_v2=def" }));
}

#[test]
fn normalizes_full_cookie_headers_with_hard_line_breaks() {
    let expected = json!({ "cookie": "loid=abcZ0FB; csv=2; reddit_session=def" });
    assert_eq!(read("Cookie: loid=abc\nZ0FB; csv=2; reddit_session=def", "auto"), expected);
    assert_eq!(read("loid=abc\nZ0FB; csv=2; reddit_session=def", "cookie"), expected);
}

#[test]
fn supports_a_bare_reddit_session_value_when_selected() {
    assert_eq!(read("abc.def", "reddit_session"), json!({ "cookie": "reddit_session=abc.def" }));
}

#[test]
fn reads_back_the_headers_it_stores() {
    let credential =
        Credential { authorization: Some("Bearer abc123".into()), cookie: Some("reddit_session=abc".into()) };
    let stored = serialize(&credential).unwrap().unwrap();
    assert_eq!(read_stored(&stored), Ok(Some(credential)));
}

/// What a request to Reddit goes out with.
async fn sent_with(credential: Credential) -> Sent {
    let web = Web::start(|_| Reply::json(json!({}))).await;
    Geddit::new(Upstream::new(true)).subreddit("test", &Access(vec![Way::Headers(credential)])).await;
    web.sent().remove(0)
}

#[tokio::test]
async fn merges_stored_headers_into_requests_to_reddit() {
    let credential =
        Credential { authorization: Some("Bearer abc123".into()), cookie: Some("reddit_session=abc".into()) };
    let sent = sent_with(credential).await;
    let headers = ["Accept", "Authorization", "Cookie"].map(|name| sent.header(name));
    assert_eq!(headers, [Some("application/json"), Some("Bearer abc123"), Some("reddit_session=abc")]);
}

#[tokio::test]
async fn does_not_send_an_invalid_stored_cookie() {
    let sent = sent_with(Credential { authorization: None, cookie: Some("reddit_session=abc\nloid=def".into()) }).await;
    assert_eq!(["Accept", "Cookie"].map(|name| sent.header(name)), [Some("application/json"), None]);
}

#[test]
fn rejects_control_characters_whitespace_in_tokens_and_oversized_input() {
    assert_refused("Bearer abc\0def", "bearer", "invalid header characters");
    assert_refused("reddit_session=abc\u{1}", "cookie", "invalid header characters");
    assert_refused("Bearer abc def", "bearer", "must not contain whitespace");
    assert_refused(&"a".repeat(20001), "auto", "too long");
    assert_eq!(read("   ", "auto"), Value::Null);
}

#[test]
fn skips_malformed_pairs_and_cookie_export_metadata() {
    let malformed = "Cookie: reddit_session=abc; flag; =nameless; bad name=1; path=/; token_v2=def";
    assert_eq!(read(malformed, "cookie"), json!({ "cookie": "reddit_session=abc; token_v2=def" }));
    let export = "reddit_session: \"abc\"\n\nDomain: .reddit.com\ntoken_v2: \"\"";
    assert_eq!(read(export, "auto"), json!({ "cookie": "reddit_session=abc" }));
    let spaced = "reddit_session=abc\n\ntoken_v2=def";
    assert_eq!(read(spaced, "cookie"), json!({ "cookie": "reddit_session=abc; token_v2=def" }));
}

#[test]
fn combines_a_bare_bearer_line_with_cookies_and_treats_unknown_types_as_auto() {
    let both = json!({ "authorization": "Bearer abc123", "cookie": "reddit_session=def" });
    assert_eq!(read("Bearer abc123\nreddit_session: def", "auto"), both);
    assert_eq!(read("Bearer abc123", "token"), json!({ "authorization": "Bearer abc123" }));
}

#[test]
fn refuses_an_authorization_header_with_a_scheme_other_than_bearer() {
    for input in ["Authorization: Basic abc", "Authorization: Basic abc\nreddit_session=def"] {
        assert_refused(input, "auto", "Only a Bearer authorization header is supported");
    }
    assert_refused("''", "bearer", "Bearer token is empty");
}

#[test]
fn explains_input_that_contains_no_credential() {
    assert_refused("hello world", "auto", "Paste a Bearer authorization header");
    assert_refused("Domain: .reddit.com", "cookie", "cookie name/value pairs");
}

#[test]
fn accepts_full_cookie_input_for_the_reddit_session_type_and_rejects_invalid_values() {
    let full = "reddit_session=abc; token_v2=def";
    assert_eq!(read(full, "reddit_session"), json!({ "cookie": full }));
    assert_refused("abc;def", "reddit_session", "session cookie value is invalid");
}

#[test]
fn reads_legacy_plain_text_values_and_ignores_empty_or_non_object_values() {
    let legacy = Credential { authorization: Some("Bearer legacy".into()), cookie: None };
    assert_eq!(read_stored("Bearer legacy"), Ok(Some(legacy)));
    for empty in ["", "42", "{}"] {
        assert_eq!(read_stored(empty), Ok(None), "{empty:?}");
    }
    assert_eq!(serialize(&Credential::default()), Ok(None));
    assert!(read_stored(r#"{"cookie":"invalid"}"#).is_err());
}

#[test]
fn describes_what_is_configured_without_exposing_values() {
    let status = credential_status(None).unwrap();
    assert_eq!((status.configured, status.description.as_str()), (false, "not configured"));
    let stored = json!({ "authorization": "Bearer secret", "cookie": "reddit_session=secret; token_v2=secret" });
    let status = credential_status(Some(&stored.to_string())).unwrap();
    let expected = (true, "bearer token and cookies (reddit_session, token_v2)");
    assert_eq!((status.configured, status.description.as_str()), expected);
}

/// The ways a user's requests go, and the plan in words.
fn plan(user: User) -> (Vec<Way>, String) {
    let dir = TempDir::new("reddit-auth");
    let db = Db::open_in(dir.path().into()).unwrap();
    (Access::of(&db, &user).unwrap().0, describe_plan(&db, &user).unwrap())
}

fn reader(headers: Option<Value>, app: Option<&str>, primary: Option<&str>) -> User {
    User {
        id: 7,
        reddit_auth_headers: headers.map(|headers| headers.to_string()),
        reddit_oauth_app_id: app.map(String::from),
        reddit_auth_primary: primary.map(String::from),
        ..User::default()
    }
}

#[test]
fn uses_a_readers_own_credential() {
    set_env(&[]);
    let authorization = "Bearer personal";
    let own = Credential { authorization: Some(authorization.into()), cookie: None };
    let (ways, _) = plan(reader(Some(json!({ "authorization": authorization })), None, None));
    assert_eq!(ways, [Way::Headers(own)]);
    assert_eq!(plan(reader(None, None, None)), (vec![], "no Reddit authentication".into()));
}

#[test]
fn chains_a_readers_credential_and_oauth_app_in_the_order_they_chose() {
    set_env(&[]);
    let own = "reddit_session=own";
    let headers = || Some(json!({ "cookie": own }));
    let id = "own-app-id-7";
    assert_eq!(plan(reader(headers(), Some(id), None)).0, [cookie(own), app(id)]);
    assert_eq!(plan(reader(headers(), Some(id), Some("oauth"))).0, [app(id), cookie(own)]);
    assert_eq!(plan(reader(None, Some(id), Some("cookie"))).0, [app(id)]);
    // A saved app ID that no longer validates is skipped, not borrowed around.
    assert_eq!(plan(reader(headers(), Some("bad id"), None)).0, [cookie(own)]);
    assert_eq!(plan(reader(None, Some("bad id"), None)).0, []);
}

#[test]
fn describes_a_saved_oauth_app_by_the_end_of_its_id() {
    let status = app_status(Some("H6-HjZ5pUPjaFQ"));
    assert_eq!((status.configured, status.description.as_str()), (true, "app ID ending in jaFQ"));
    for unusable in [None, Some("bad id")] {
        let status = app_status(unusable);
        assert_eq!((status.configured, status.description.as_str()), (false, "not configured"));
    }
}

#[test]
fn knows_when_requests_authenticate_and_which_way_goes_first() {
    assert!(!Access::default().is_authenticated());
    assert!(Access(vec![app("own-app-id-7")]).is_authenticated());
    assert!(Access(vec![cookie("a=b")]).is_authenticated());
    let primaries = [Some("oauth"), Some("cookie"), Some("bearer"), None].map(normalize_primary);
    assert_eq!(primaries, ["oauth", "cookie", "cookie", "cookie"]);
}

#[test]
fn accepts_an_installed_apps_id_trimmed_and_unquoted() {
    let id = |input| normalize_app_id(input).ok().flatten();
    assert_eq!(id(" H6-HjZ5pUPjaFQ ").as_deref(), Some("H6-HjZ5pUPjaFQ"));
    assert_eq!(id("\"abcdefghij_KLMNOPQRSTU\"").as_deref(), Some("abcdefghij_KLMNOPQRSTU"));
    assert!(matches!(normalize_app_id(""), Ok(None)));
}

#[test]
fn rejects_anything_that_cant_be_an_app_id() {
    for input in ["short", "has space inside", &"a".repeat(41), "id:secret_value", "line\nbreak-app-id"] {
        let refusal = normalize_app_id(input).err().unwrap().to_string();
        assert!(refusal.contains("Reddit app ID is invalid"), "{refusal}");
    }
}

#[test]
fn the_instances_app_is_on_only_with_use_reddit_oauth_and_a_usable_id_as_in_teddit() {
    for on in ["true", "1"] {
        set_env(&[("USE_REDDIT_OAUTH", on), ("REDDIT_APP_ID", " instance-app-1 ")]);
        assert_eq!(instance_app_id().as_deref(), Some("instance-app-1"));
    }
    for settings in [
        &[("REDDIT_APP_ID", "instance-app-1")][..],
        &[("USE_REDDIT_OAUTH", "false"), ("REDDIT_APP_ID", "instance-app-1")],
        &[("USE_REDDIT_OAUTH", "true")],
        &[("USE_REDDIT_OAUTH", "true"), ("REDDIT_APP_ID", "not an app id")],
    ] {
        set_env(settings);
        assert_eq!(instance_app_id(), None, "{settings:?}");
    }
    set_env(&[("USE_REDDIT_OAUTH", "TRUE")]);
    assert!(is_instance_app_on());
    set_env(&[]);
    assert!(!is_instance_app_on());
}

#[test]
fn the_instances_app_backs_up_a_users_own_ways_and_an_app_with_its_id_is_tried_once() {
    set_env(&[("USE_REDDIT_OAUTH", "true"), ("REDDIT_APP_ID", "instance-app-1")]);
    let own = "reddit_session=own";
    let headers = || Some(json!({ "cookie": own }));
    let expected = "your saved credential, then this instance's OAuth app";
    assert_eq!(plan(reader(headers(), None, None)), (vec![cookie(own), app("instance-app-1")], expected.into()));
    let same_app = reader(headers(), Some("instance-app-1"), Some("oauth"));
    let expected = "your OAuth app, then your saved credential";
    assert_eq!(plan(same_app), (vec![app("instance-app-1"), cookie(own)], expected.into()));
}
