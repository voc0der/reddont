use crate::support::{assert_has, assert_lacks, assert_matches, certificate};
use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der, PublicKeyX509Der};
use aws_lc_rs::rsa::{KeyPair, KeySize};
use aws_lc_rs::signature::KeyPair as _;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use reddont::jwt_key::{MIN_JWT_KEY_LENGTH, resolve_jwt_key};
use std::collections::HashSet;

fn pem(label: &str, der: &[u8]) -> String {
    let encoded = STANDARD.encode(der);
    let lines: Vec<&str> = encoded.as_bytes().chunks(64).map(|line| str::from_utf8(line).unwrap()).collect();
    format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
}

#[track_caller]
fn assert_kept(key: &str) {
    let resolved = resolve_jwt_key(Some(key)).unwrap();
    assert_eq!((resolved.key.as_str(), resolved.generated), (key, false));
}

#[test]
fn is_the_setting_as_given_when_set() {
    assert_kept(" a long enough configured session secret ");
    // The minimum itself, and the output of `openssl rand -hex 32`.
    assert_kept(&"k".repeat(MIN_JWT_KEY_LENGTH));
    assert_kept(&"0123456789abcdef".repeat(4));
}

#[test]
fn is_256_random_bits_new_each_start_when_the_setting_is_unset_or_blank() {
    let keys: HashSet<String> = [None, Some(""), Some("  \n")]
        .into_iter()
        .map(|setting| {
            let resolved = resolve_jwt_key(setting).unwrap();
            assert!(resolved.generated);
            assert_matches(&resolved.key, "^[0-9a-f]{64}$");
            resolved.key
        })
        .collect();
    assert_eq!(keys.len(), 3);
}

#[test]
fn refuses_a_setting_shorter_than_32_characters_without_naming_it() {
    assert_eq!(MIN_JWT_KEY_LENGTH, 32);
    // Whitespace around the key doesn't count toward its length, and a
    // character outside ASCII counts once.
    let padded = format!("{}{}\n", " ".repeat(8), "k".repeat(31));
    for key in ["password", &"k".repeat(31), &padded, &"🔑".repeat(31)] {
        let refusal = resolve_jwt_key(Some(key)).unwrap_err();
        assert_has(&refusal, "JWT_SECRET_KEY is shorter than 32 characters, so reddont did not start.");
        assert_has(&refusal, "openssl rand -hex 32");
        assert_lacks(&refusal, key.trim());
    }
}

#[test]
fn refuses_a_key_or_certificate_which_cant_sign_sessions_without_naming_it() {
    let rsa = KeyPair::generate(KeySize::Rsa2048).unwrap();
    let private = AsDer::<Pkcs8V1Der>::as_der(&rsa).unwrap();
    let public = AsDer::<PublicKeyX509Der>::as_der(rsa.public_key()).unwrap();
    let (certificate, ec) = certificate();
    for (what, key) in [
        ("an RSA private key", pem("PRIVATE KEY", private.as_ref())),
        ("an EC private key", ec.clone()),
        ("a private key with a note above it", format!("session key\n{ec}")),
        ("a public key", pem("PUBLIC KEY", public.as_ref())),
        ("a certificate", certificate),
    ] {
        let refusal = resolve_jwt_key(Some(&key)).expect_err(what);
        assert_has(&refusal, "JWT_SECRET_KEY is a private key, public key or certificate");
        assert_has(&refusal, "so reddont did not start.");
        assert_has(&refusal, "openssl rand -hex 32");
        for line in key.trim().lines() {
            assert_lacks(&refusal, line);
        }
    }
}

#[test]
fn keeps_a_key_it_cant_read_which_signs_sessions_as_plain_text() {
    let (_, ec) = certificate();
    let rsa = KeyPair::generate(KeySize::Rsa2048).unwrap();
    assert_kept(&pem("ENCRYPTED PRIVATE KEY", AsDer::<Pkcs8V1Der>::as_der(&rsa).unwrap().as_ref()));
    // On one line.
    assert_kept(&ec.replace(['\r', '\n'], ""));
}
