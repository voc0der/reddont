//! reddont: a self-hosted front end for Reddit.

pub mod api_auth;
pub mod app;
pub mod auth;
pub mod cookies;
pub mod crypto;
pub mod db;
pub mod env;
pub mod geddit;
pub mod ip;
pub mod js;
pub mod jwt_key;
pub mod limits;
pub mod logger;
pub mod media_proxy;
pub mod oidc;
pub mod params;
pub mod passwords;
pub mod proxy_trust;
pub mod reddit_account;
pub mod reddit_auth;
pub mod reddit_cleanup;
pub mod reddit_oauth;
pub mod routes;
pub mod upstream;
pub mod utils;
pub mod views;
pub mod web;

#[cfg(feature = "test-hooks")]
pub mod test_hooks;
