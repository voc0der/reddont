# Reverse proxy and HTTPS

Use an HTTPS address when sharing an instance or installing the PWA on a
phone. reddont can accept HTTP behind a TLS-terminating proxy or serve HTTPS
directly.

## TLS at a reverse proxy

Point the proxy to the app's HTTP listener, normally `http://reddont:3000`
on a shared Docker network or `http://127.0.0.1:3000` on the same host.

- Serve the app at the root of its hostname, such as `https://reddont.example.com/`.
  Routes and assets use root-relative paths; a subpath deployment is not supported.
- Preserve the public `Host` and send the correct `X-Forwarded-Proto`.
- Keep `REDDONT_DISABLE_SSL` unset or `false` when browsers use HTTPS, even
  when the proxy-to-app connection is HTTP.
- Leave `REDDONT_SSL_CERT_PATH` and `REDDONT_SSL_KEY_PATH` unset when the
  proxy handles TLS.
- Allow request bodies of up to 2 MB. **load more comments** sends back the ID
  of every hidden reply in a group, and the largest discussions approach that
  size. nginx's default `client_max_body_size` of 1 MB covers groups of about
  65,000 replies.
- The proxy needs no compression of its own: reddont compresses its pages,
  styles, and scripts with Brotli or gzip, whichever the browser accepts.

Set `REVERSE_PROXY_WHITELIST` to the proxy IPs. reddont then reads the
client's address from the proxy's `X-Forwarded-For`, so the browser rate limit
and the [failed sign-in limits](../administration/accounts.md#failed-sign-ins)
count each client on its own, and the scheme from `X-Forwarded-Proto`.
Forwarded headers from any other address are ignored. Without the list, OIDC
and remote header login count forwarded headers only from loopback and
private-network addresses, and password-only deployments count none, so every
client shares the proxy's address and its budgets. Header authentication still
separately checks the direct proxy address.

Leave `REMOTE_HEADER_LOGIN` unset if you do not use header SSO. Even the
nonempty string `false` counts as header login for that default, although it
does not enable header login.

## API requests through a proxy

The API uses the direct TCP peer for both its address allowlist and request
budget. It does not use `X-Forwarded-For` for these checks. If the proxy is
allowed in `API_WHITELIST`, all clients forwarded by that proxy pass the
address check and share its API rate budget; each still needs an API key.

Restrict clients at the proxy when you need a client-specific network rule.
`REVERSE_PROXY_WHITELIST` does not grant API access. See
[API source addresses](../reference/api.md#source-addresses).

## Caching proxied media

With [`MEDIA_PROXY=stream`](../reference/environment.md#media), reddont
fetches an image or video from Reddit every time a browser asks for one. A
caching proxy can keep the files instead: they're all under `/proxy/`, their
URLs never change, and they arrive with Reddit's caching headers. For nginx:

```nginx
# In the http block: up to 10 GB, dropping files nobody asked for in a week.
proxy_cache_path /var/cache/nginx/reddont-media levels=1:2
                 keys_zone=reddont_media:10m max_size=10g inactive=7d
                 use_temp_path=off;

# In the server block, beside the location that proxies to reddont.
location /proxy/ {
    proxy_pass http://reddont:3000;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_cache reddont_media;
    proxy_cache_lock on;
}
```

nginx asks reddont for whole files and answers a video player's byte-range
requests from its cache. It serves a cached file without asking reddont, so
without checking the reader's session: anyone with the URL of a cached file
can load it.

## Direct HTTPS

Mount certificate and key files into the container and point reddont at
their container paths:

```yaml
environment:
  REDDONT_SSL_CERT_PATH: "/certs/fullchain.pem"
  REDDONT_SSL_KEY_PATH: "/certs/privkey.pem"
volumes:
  - ./certs:/certs:ro
```

Both paths must be nonempty to start an HTTPS listener. If either is missing,
the app starts HTTP. If both are supplied but cannot be read or used, startup
fails. The runtime user selected by `PUID`/`PGID` must be able to read them.

The HTTPS listener uses `REDDONT_PORT` (default `3000`); there is no second
HTTP listener. Restart the app after renewing its certificates because they
are read at startup.

## Login problems after enabling HTTPS

Clear stale site cookies, reload the page, and check the public scheme,
cookie setting, and proxy headers. With OIDC, the provider callback must
exactly match `OIDC_REDIRECT_URI`, including scheme and path.

See [troubleshooting](../reference/troubleshooting.md).
