//! Everything the routes share, set up once at startup.
use crate::db::Db;
use crate::env;
use crate::geddit::Geddit;
use crate::js::parse_number;
use crate::jwt_key::JwtKey;
use crate::limits::{LoginLimits, RateLimit};
use crate::media_proxy::{self, MediaProxy};
use crate::oidc::Oidc;
use crate::proxy_trust::{PRIVATE_NETWORKS, TrustedProxies, trust_proxy_setting};
use crate::reddit_account::Accounts;
use crate::reddit_cleanup::Cleanups;
use crate::reddit_oauth::{instance_app_id, is_instance_app_on};
use crate::upstream::Upstream;
use crate::utils::assets::Assets;
use crate::web::Resources;
use std::sync::Arc;

pub struct App {
    pub db: Arc<Db>,
    pub reddit: Geddit,
    pub accounts: Accounts,
    pub cleanups: Cleanups,
    pub oidc: Oidc,
    /// Signs sessions.
    pub session_key: String,
    pub trusted_proxies: TrustedProxies,
    pub media: Option<MediaProxy>,
    pub resources: Resources,
    pub assets: Arc<Assets>,
    /// REDDONT_THEME, the name of an extra stylesheet.
    pub theme: Option<String>,
    pub login_limits: LoginLimits,
    pub page_limit: RateLimit,
    /// Feed pollers ask far more often than a browsing human, so the API has a
    /// budget of its own.
    pub api_limit: RateLimit,
    /// Whether reddont itself serves HTTPS.
    pub is_tls: bool,
}

/// A number of requests from the environment, or `usual` without a usable one.
fn request_limit(name: &str, usual: u32) -> u32 {
    let set = env::non_empty(name).map(|value| parse_number(&value));
    set.filter(|limit| *limit >= 0.0).map_or(usual, |limit| limit as u32)
}

/// Asks for the instance's app token at startup, so a wrong REDDIT_APP_ID shows
/// in the log right away.
fn start_instance_app(reddit: &Geddit) {
    if let Some(app_id) = instance_app_id() {
        crate::info!("Reddit OAuth app from REDDIT_APP_ID is on for every user");
        let reddit = reddit.clone();
        tokio::spawn(async move {
            if reddit.check_app(&app_id).await {
                crate::info!("Reddit granted the instance's OAuth app a token");
            }
        });
    } else if is_instance_app_on() {
        crate::warn!(
            "USE_REDDIT_OAUTH is on, but REDDIT_APP_ID isn't an installed app's ID; the instance's OAuth app is off"
        );
    }
}

/// Forwarded headers count only from a trusted proxy.
fn trusted_proxies(oidc_enabled: bool) -> TrustedProxies {
    let Some(listed) = trust_proxy_setting(oidc_enabled) else { return TrustedProxies::default() };
    if listed == PRIVATE_NETWORKS {
        crate::warn!(
            "REVERSE_PROXY_WHITELIST is empty: forwarded headers count only from loopback and private-network addresses. Set it to your proxy's address."
        );
    }
    match TrustedProxies::compile(&listed) {
        Ok(proxies) => {
            crate::info!(format!("Trust proxy enabled for: {}", listed.join(", ")));
            proxies
        }
        Err(error) => {
            crate::error!(format!(
                "REVERSE_PROXY_WHITELIST should list IP addresses or CIDR ranges; forwarded headers count from no one. {error}"
            ));
            TrustedProxies::default()
        }
    }
}

impl App {
    pub async fn start(key: JwtKey, is_tls: bool) -> Result<App, Box<dyn std::error::Error + Send + Sync>> {
        if key.generated {
            crate::warn!(
                "JWT_SECRET_KEY is unset: sessions are signed with a random key made at startup, so they end when reddont restarts, and so do stored OIDC refresh tokens. Set JWT_SECRET_KEY to a long random value, such as the output of `openssl rand -hex 32`."
            );
        }
        let upstream = Upstream::new(true);
        let reddit = Geddit::new(upstream.clone());
        start_instance_app(&reddit);
        // When that fails it logs why, and the server still starts.
        let oidc = Oidc::initialize(upstream, &key.key).await;
        crate::info!(if oidc.is_enabled() { "OIDC enabled" } else { "OIDC not enabled" });
        let trusted_proxies = trusted_proxies(oidc.is_enabled());

        let db = Arc::new(Db::open()?);
        let sources = crate::api_auth::Sources::read();
        crate::info!(format!(
            "API (/api/v1) source whitelist: {}{}",
            sources.describe(),
            if sources.configured { "" } else { " (default)" }
        ));
        let media = media_proxy::start(&db.data_dir)?;
        let accounts = Accounts::new(reddit.clone());
        let resources = Resources::find();
        Ok(App {
            cleanups: Cleanups::new(db.clone(), reddit.clone(), accounts.clone()),
            accounts,
            reddit,
            oidc,
            session_key: key.key,
            trusted_proxies,
            media,
            assets: resources.assets.clone(),
            resources,
            theme: env::non_empty("REDDONT_THEME"),
            login_limits: LoginLimits::default(),
            page_limit: RateLimit::new(request_limit("RATE_LIMIT", 100)),
            api_limit: RateLimit::new(request_limit("API_RATE_LIMIT", 600)),
            is_tls,
            db,
        })
    }
}
