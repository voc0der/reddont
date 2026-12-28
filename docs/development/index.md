# Local development

The server is written in Rust, with axum, SQLite, and pages written in Rust
with maud. What runs in the browser, in `src/public/` and `src/views/scripts/`,
is plain JavaScript and CSS, with no bundle step. The tests are in Rust too.

## Run with Cargo

Install [Rust](https://rustup.rs/) 1.90 or newer and a C compiler, then:

```sh
git clone https://github.com/voc0der/reddont.git
cd reddont
REDDONT_DATA_DIR="$PWD/.local-data" \
  REDDONT_DISABLE_SSL=true \
  HTTP_BINDING=127.0.0.1 \
  cargo run
```

Open <http://localhost:3000/register> for a fresh database. This gives
development its own data directory. Set `JWT_SECRET_KEY` in your local
environment if you want sessions to survive restarts. It must be at least 32
characters, such as the output of `openssl rand -hex 32`.

Pages and the scripts in `src/views/scripts/` are compiled in, so an edit to
them shows after the next `cargo run`. An edit to a file in `src/public/` shows
on the next reload.

To run reddont elsewhere without Docker, build it with `cargo build --release`
and keep `public/`, `assets/` and `vendor/` from `src/` in a `src` folder beside
`target/release/reddont`, or name their folder in
[`REDDONT_RESOURCES`](../reference/environment.md#server-and-storage).

`REDDONT_PORT` changes the listener port. Set any credentials through local
environment configuration, and keep them out of source control.

## Tests

```sh
cargo test                              # everything
cargo test --test suite saved::         # one file of the suite, tests/suite/saved.rs
cargo clippy --workspace --all-targets
cargo fmt --all
```

The suite in `tests/suite/` covers Reddit credential parsing, API access
controls and routes, Atom feeds, self-text decoding, post rendering, the app
icons, and the browser's scripts. It starts real servers on temporary localhost
ports with temporary SQLite databases, so run it in an environment that permits
binding a local port. The scripts in `src/public/` run in
[QuickJS](https://bellard.org/quickjs/), built into the suite, on the small
stand-ins for a page and a service worker in `tests/suite/tab/`.

`cargo clippy --workspace` and [`cargo coverage`](coverage.md) need a current
stable Rust. The rest works on 1.90.

Cargo builds the tests with the `test-hooks` feature, which lets the suite stand
in for Reddit, the sender's address and the clock. Such a build sends every
outside request to the suite, or fails it; a release has none of this code.

With the [screenshot harness dependencies](documentation.md#regenerating-screenshots)
installed, run
`npm --prefix dev/screenshots run test:comments` to check comment loading in
Chromium. This covers manual and automatic loading at desktop and
phone widths across all themes, retries, and navigation without JavaScript. It
uses a temporary database and simulated upstream responses.

`npm --prefix dev/screenshots run test:feed` checks in Chromium that going back
to an infinitely scrolled feed restores the posts already loaded and the
reader's place, at desktop and phone widths. Chromium runs there without the
back/forward cache, as a phone often does, so going back reloads the feed page.

See [test coverage](coverage.md) for the README badge's scope, calculation,
and the commands to reproduce and refresh it.

## Source map

| Path | Responsibility |
| --- | --- |
| `src/main.rs`, `src/app.rs` | Startup, and what the routes share. |
| `src/web/` | Listening, TLS, request steps such as CSRF and rate limits, replies, and static files. |
| `src/routes/` | Browser routes, account setup, preferences, SSO callbacks, and in `api.rs` the read-only JSON and feed endpoints. |
| `src/db.rs` | SQLite schema, data path, and migrations. |
| `src/auth.rs`, `src/oidc.rs`, `src/api_auth.rs` | Browser sessions, OIDC, and API authorization. |
| `src/geddit.rs`, `src/reddit_auth.rs`, `src/upstream.rs` | Upstream requests and per-user Reddit credentials. |
| `src/views/` | Pages and reusable UI, and in `scripts/` the scripts written into them. |
| `src/public/` | Shared `styles.css`, phone `mobile.css`, desktop `desktop.css`, the service worker, the web app manifest, and icons. |
| `src/vendor/` | The copy of [dash.js](https://github.com/Dash-Industry-Forum/dash.js) that plays videos. |
| `src/utils/` | Feed serialization, HTML decoding, and versioned asset addresses. |
| `src/js.rs` | Reading Reddit's loosely typed JSON. |
| `tests/suite/` | The test suite, its helpers, and in `fuzz/` the fuzz tests. |
| `dev/` | The coverage, fuzz and screenshot tools, and the dash.js updater. |
| `branding/` | The logo's vector sources, wordmarks, and PNG sizes. |

## Nix

The repository also contains `flake.nix`, with a development shell,
`reddont` package, default app, and NixOS module. Enter the development shell
with `nix develop`; the direct Cargo workflow above is the simplest way to work
on the app.

The package reads its version from `Cargo.toml` and its dependencies from
`Cargo.lock`, so neither needs a change in `flake.nix`. `flake.lock` has to pin
a nixpkgs whose Rust is new enough for `Cargo.toml`. A successful test run alone
does not verify Nix packaging: run `nix build`.

## Dependency updates

[Renovate](https://docs.renovatebot.com/) runs from
[`.github/workflows/renovate.yml`](https://github.com/voc0der/reddont/blob/main/.github/workflows/renovate.yml),
configured in
[`.github/renovate.json5`](https://github.com/voc0der/reddont/blob/main/.github/renovate.json5).
It runs hourly, after every push to `main`, and when a pull request check
finishes on a `renovate/*` branch. It keeps crates, npm packages, GitHub Actions,
and the documentation dependency up to date.

- Minor and patch updates share one pull request, which merges on its own
  once its checks pass and the release is 3 days old.
- Majors wait for approval on the Dependency Dashboard issue.
- `dashjs` gets its own pull request, whose tests fail until
  `bash dev/vendor/dash.sh` has put that release's files in `src/vendor/`.
- A daily lockfile refresh updates indirect dependencies and also merges on
  its own.
- Security fixes skip the wait. Renovate opens them from the repository's
  Dependabot alerts and from osv.dev.

Renovate signs in as a GitHub App through the `RENOVATE_APP_CLIENT_ID`
variable and the `RENOVATE_APP_PRIVATE_KEY` secret. Dependabot alerts, secret
scanning, and push protection are set under the repository's
**Settings > Security**.

## Making changes

See [publishing images](releases.md) for the `nightly` pull request label,
manual releases, and container version tags.

Keep database changes in the migration mechanism and preserve existing data.
Run the relevant tests after changing routes, authentication, or rendering.
For container changes, also validate `docker compose config` and build the
Dockerfile.

Pull requests also run the [security scans](security.md): CodeQL, Semgrep,
dependency, credential and workflow audits, fuzz tests, and a ZAP scan of the
built image. Each fails on findings; that page has their local commands and how
to record a reviewed false positive.

Update the corresponding documentation when changing an environment
variable, route, or UI setting. See [working on the docs](documentation.md).
