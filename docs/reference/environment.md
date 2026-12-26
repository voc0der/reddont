# Environment variables

Set these on the application process or under Compose's `environment:`.
Recreate a container after changing its environment. Omit optional settings
when unused.

## Server and storage

`REDDONT_PORT`
:   Listener port. Default: `3000`. Used for either HTTP or HTTPS.

`HTTP_BINDING`
:   Listener address. Default: `0.0.0.0`. Keep this inside Docker when other
    containers need to connect; restrict exposure using Docker's published ports.

`REDDONT_SSL_CERT_PATH` and `REDDONT_SSL_KEY_PATH`
:   Certificate and private-key paths, as seen by the app. No default.
    Both must be set to enable direct HTTPS. See [HTTPS](../deployment/reverse-proxy.md).

`REDDONT_DATA_DIR`
:   Explicit directory for `reddont.db`. Otherwise use `/data` if it exists,
    then `$XDG_DATA_HOME/reddont`, then `~/.local/share/reddont`.

`XDG_DATA_HOME`
:   Base data directory for a non-container installation when neither
    `REDDONT_DATA_DIR` nor `/data` takes precedence.

`REDDONT_RESOURCES`
:   Folder that holds `public/`, `assets/` and `vendor/`. Default: `src` or
    `../share/reddont` beside the program, then `src` in the working directory.
    The container image and the Nix package need no setting.

`NODE_EXTRA_CA_CERTS`
:   Path of a PEM file with certificate authorities to trust besides the public
    ones, such as a private one that issued your OIDC provider's certificate.
    No default. A file that can't be read is ignored, with a warning in the log.

`HTTPS_PROXY`, `HTTP_PROXY` and `NO_PROXY`
:   Proxy for reddont's own requests to Reddit and the OIDC provider, and the
    hosts to reach without it. No default.

`PUID` and `PGID`
:   Container runtime user and group IDs. Default: `1000` for each. Used by
    the image entrypoint; they do not change the user of a directly launched process.

## Login and proxy settings

`JWT_SECRET_KEY`
:   Persistent session-signing secret, also used to derive the encryption key
    for OIDC refresh tokens. Use a long random value, such as the output of
    `openssl rand -hex 32`. It must be at least 32 characters, not counting
    spaces around it, and not a private key, public key or certificate in PEM
    format, which can't sign sessions: reddont doesn't start with either and
    logs why. Changing it signs everyone out once. Default: a random 256-bit
    key generated on each start, with a warning in the log; sessions and stored
    OIDC refresh tokens then last only until the next restart.

`REDDONT_DISABLE_SSL`
:   Default: secure login cookies, named with the `__Host-` prefix
    (`__Host-auth_token`, `__Host-csrf_token`). The exact value `true` removes
    their Secure flag and prefix for HTTP-only deployments. It does not
    disable the HTTPS listener.

`REMOTE_HEADER_LOGIN`
:   Enable remote header SSO with `true` or `1`. Default: disabled when
    unset. Leave unset when unused; with `REVERSE_PROXY_WHITELIST` empty, a
    nonempty `false` still makes the server count forwarded headers from
    loopback and private-network addresses.

`ADMIN_GROUP`
:   Administrator group for remote header login. Default: `admin`.

`REVERSE_PROXY_WHITELIST`
:   Comma-separated trusted direct proxy IPs. `X-Forwarded-For` and
    `X-Forwarded-Proto` count only from these, for the client address that
    the browser rate limit and failed sign-in limits count by. Default:
    unset; then, with OIDC or header login on, forwarded headers count only
    from loopback and private-network addresses (10.0.0.0/8, 172.16.0.0/12,
    192.168.0.0/16, fc00::/7, link-local), and otherwise from no one. Header
    SSO independently accepts only loopback or explicitly listed IPs, not
    CIDRs. This setting does not configure API access.

See [accounts](../administration/accounts.md), [SSO](../administration/sso.md),
and [reverse proxies](../deployment/reverse-proxy.md).

## API

`API_WHITELIST`
:   Default when unset or empty: `127.0.0.1,::1`. Accepts comma-separated IPs
    and IPv4/IPv6 CIDRs. `off` disables access; `*` allows all source addresses.
    The check uses the direct TCP peer, not forwarded headers. Keys are still
    required for all endpoints except the whitelisted health probe.

`API_RATE_LIMIT`
:   Maximum API requests per 15-minute window per direct peer address.
    Default: `600`. Use a positive integer.

See [API and feeds](api.md).

## Reddit

`REDDONT_READ_ONLY`
:   Set to `true` or `1` to enforce read-only Reddit access for every account.
    When unset, each user starts in Read-only and can turn it off in Preferences.

`USE_REDDIT_OAUTH`
:   `true` or `1` turns on the Reddit OAuth app that `REDDIT_APP_ID` names,
    for every signed-in user, as in teddit. Default: off. Users with no cookie
    or app of their own use it first, then what other users share; everyone
    else falls back to it after their own. At startup, reddont asks Reddit for
    the app's token and logs whether it got one.

`REDDIT_APP_ID`
:   The ID of an "installed app" from <https://old.reddit.com/prefs/apps/>, the
    string under its name. No default. Used only with `USE_REDDIT_OAUTH`;
    when it isn't an app ID, reddont logs a warning and leaves the app off.

See [preferences and credentials](../usage/preferences.md#reddit-credentials).

## Media

`MEDIA_PROXY`
:   Where browsers load Reddit's images and video from. Unset, they load them
    from Reddit's media servers (`i.redd.it`, `preview.redd.it`, `v.redd.it`
    and others), which see each reader's address and what they look at.
    `stream` passes each file through reddont as it arrives, so browsers
    contact only reddont. `disk` also saves each file in `MEDIA_CACHE_DIR`
    the first time it's asked for and serves the saved copy after that.
    Default: unset. Pages then load media from `/proxy/<host>/<path>`, which
    needs a signed-in session and doesn't count toward `RATE_LIMIT`. Every
    image and video uses the instance's own bandwidth. Links to Reddit, and
    media hosted elsewhere, such as Imgur, still load directly. To cache
    `stream` mode's files, see
    [caching proxied media](../deployment/reverse-proxy.md#caching-proxied-media).

`MEDIA_CACHE_DIR`
:   Where `MEDIA_PROXY=disk` saves files. Default: `media-cache` in the data
    directory. Nothing limits its size, and video fills it quickly.

`MEDIA_CACHE_HOURS`
:   How long `MEDIA_PROXY=disk` keeps each saved file. Default: `24`. `0`
    keeps files until you delete them. reddont checks every hour and deletes
    only the files it saved.

## OpenID Connect

`OIDC_ENABLED`
:   Default: disabled. `true`, `1`, or `yes` enables initialization. The
    required settings below must be present and provider discovery must succeed.

`OIDC_ISSUER_URL`
:   Provider issuer URL. Required when OIDC is enabled; no default.

`OIDC_CLIENT_ID`
:   Registered client identifier. Required when OIDC is enabled; no default.

`OIDC_CLIENT_SECRET`
:   Registered client secret. Required by the current initialization path;
    no default.

`OIDC_REDIRECT_URI`
:   Public callback URL, for example
    `https://reddont.example.com/auth/oidc/callback`. Required; no default.

`OIDC_SCOPE`
:   Requested scopes. Default: `openid profile email`. Add provider-supported
    scopes for group claims or refresh tokens as needed.

`OIDC_CLIENT_AUTH_METHOD`
:   Default: `client_secret_post`. Match your provider's token endpoint
    authentication method: `client_secret_post`, `client_secret_basic`,
    `client_secret_jwt`, or `none`. All of them still require
    `OIDC_CLIENT_SECRET`, though `none` never sends it. Prefer a confidential
    client with a shared-secret method. There is no setting for a private key,
    so `private_key_jwt`, like any unknown value, logs a warning and uses the
    default. A warning is also logged when the provider does not list the
    method as supported.

`OIDC_AUTO_REGISTER`
:   Default when omitted: `true`. Create users whose identity does not match
    an existing account. `false` disables creation; matching local usernames
    can still be linked. Use `true`/`false` or `1`/`0`; an empty value is false.

`OIDC_FIRST_USER_ADMIN`
:   Default when omitted: `true`. Grant admin at the first OIDC login on an
    empty database. Subsequent logins calculate the role from claims.
    An empty value is false.

`OIDC_GROUP_CLAIM`
:   Claim path used to extract groups. Falls back to `OIDC_ADMIN_CLAIM` when
    supplied, otherwise `groups`. Supports dotted paths and simple indexes.

`OIDC_ADMIN_CLAIM`
:   Claim path used for administrator matching. Falls back to
    `OIDC_GROUP_CLAIM`, otherwise `groups`.

`OIDC_ADMIN_VALUE`
:   Value identifying administrators. Default: `admin`. Matching is
    case-insensitive against the admin claim and extracted groups.

`OIDC_ALLOWED_GROUPS`
:   Comma-separated permitted groups. Default: no additional group restriction.
    A user must match at least one when configured; matching is case-insensitive.

## Appearance and logging

`REDDONT_THEME`
:   Optional stylesheet name in `src/public`, without `.css`. Default: unset.
    In the container image that folder is `/home/bun/app/src/public`: mount your
    stylesheet there. Separate from each user's theme preference.

`LOG_LEVEL`
:   `debug`, `info`, `warn`, or `error`. Default: `info`. Inspect logs before
    sharing them, especially when debug logging authentication flows.

`RATE_LIMIT`
:   Browser request limit per 15-minute window per IP. Default: `100`.
    API requests use their separate limit. Use a positive integer.
