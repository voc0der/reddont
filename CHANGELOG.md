# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/).

## [Unreleased]

### Added

- Paste a link to a Reddit post, comment or community into any search box to
  open it in reddont. Share links and `redd.it` links work too
- **Sync from Reddit** on the subscriptions page compares your list with your
  Reddit account's. Add what's missing and keep the rest, or match Reddit
  exactly. It needs your own session cookie or bearer token, and only reads from
  Reddit

### Changed

- **If you use `REDDONT_THEME` with Docker, mount your stylesheet in
  `/app/src/public` instead of `/home/bun/app/src/public`.** The app's folder in
  the image is now `/app`; the old one was named after Bun, which reddont no
  longer uses. With the old mount, pages load without your stylesheet. Your data
  in `/data` stays where it is

## [0.3.0] - 2026-12-26

**⚠️ This release is a full rewrite of the server, from JavaScript to Rust.**
Updating needs no steps, but every part of the server is new code. If your
install is complicated, for example with single sign-on, a reverse proxy, several
accounts or scripts that use the API,
[back it up first](https://voc0der.github.io/reddont/deployment/maintenance/#back-up).
If something breaks, set the image back to `0.2.5`, which still reads your
database, and [open an issue](https://github.com/voc0der/reddont/issues).

### Changed

- The server is now written in Rust instead of JavaScript. Pages, addresses,
  settings, the API and your database stay the same. The Docker image is about a
  quarter of its former size, and reddont stops within a second instead of
  making Docker wait ten
- Running reddont without Docker now takes Rust instead of Bun; see
  [local development](https://voc0der.github.io/reddont/development/). It no
  longer reads a `.env` file by itself, as Bun did for it: set variables in the
  environment. Docker Compose still reads yours
- An error page no longer shows where in the code the error happened

### Fixed

- **Back to feed** on a post's page only leads to reddont. A link to a post
  could carry another site's address in `from=`, and the page used it unchecked
- Pasting a list into **Bulk add** on the subscriptions page can't run code
  hidden in it. A name is now always shown as plain text, and its × button also
  works when the name holds a quote
- Registering from an invite link works after a mistake, such as passwords that
  don't match or a username someone has. The form forgot the invite, so the next
  try said one was required
- An invite stays usable when saving the new account fails
- reddont no longer starts with a `JWT_SECRET_KEY` that is a private key, public
  key or certificate in PEM format. It started, but no one could sign in: such a
  key can't sign a session, or signs one that is then refused. The log now says
  why reddont stopped and how to make a key with `openssl rand -hex 32`, and
  never shows the key itself. Any key that lets you sign in today works as before

## [0.2.5] - 2026-12-22

### Changed

- Pages load much faster, above all the first one. In a test with a new
  browser and a simulated Reddit, a feed took 1.6 seconds instead of 6.7 on
  desktop and 2.7 instead of 14.2 on a phone, and downloaded 0.2 MB and 1.3 MB
  instead of 13 MB:
    - Thumbnails load at the size your screen shows them. Each was Reddit's
      1080-pixel copy, or for a gallery the original, in a 70-pixel box. They
      look as sharp as before
    - Page templates compile once, the feed's and comments' at startup, rather
      than for every page, which had kept every other request waiting too
    - Pages, styles, scripts, and the API's JSON and feeds are compressed, and
      browsers keep styles and scripts until an update changes them
    - The video player's script, bigger than the rest of a page together, loads
      after the page, and only when there's a video on it
- When posts older than the time range leave a page of home, **popular**, or
  **all** short, reddont usually fills it with one larger request to Reddit,
  rather than up to four more, one after another
- Installing the app, or updating it, no longer loads your home feed from
  Reddit again in the background

### Fixed

- `OIDC_CLIENT_AUTH_METHOD` now takes effect. reddont sent
  `client_secret_post` whatever it said, so providers that accept only
  `client_secret_basic` or `client_secret_jwt` refused every sign-in. **If you
  set it to anything else, check that it matches your provider before
  updating**; unset, nothing changes. `private_key_jwt` and unknown values
  still use `client_secret_post`, now with a warning in the log. The log also
  warns when the provider doesn't list the method in use

## [0.2.4] - 2026-12-21

### Added

- With Read-only unchecked, the header shows your Reddit account's karma
  after your name, as old reddit's does: post karma, then comment karma. Each
  opens that account's posts or comments in reddont, newest first and in
  pages, with **comments** and **submitted** tabs; your comments show **edit**
  and **delete**. On a phone, the **⋯** menu has **Your posts** and **Your
  comments**, each with its karma

### Changed

- On a phone, the navigation drawer lists your subscriptions under **Home**,
  **Popular**, and **All**, so opening a community no longer goes through the
  subscriptions page. Each shows its initial on a color, the page you're on
  is highlighted, and **Edit** opens the subscriptions page. With more than
  ten, a filter and **Recent**, the five you visited last in this browser,
  join the list. Search and the account links left the drawer; they're the
  header's search button and **⋯** menu
- On the subscriptions page, **++** is now **Bulk add**, and **Unsubscribe
  All** sits below the list rather than beside the filter. On a phone, each
  community ends its row with the **Joined** toggle from its own page

## [0.2.3] - 2026-12-12

### Added

- Edit and delete your own posts and comments. With Read-only unchecked, the
  posts and comments of the Reddit account your credential signs in to show
  **edit** and **delete** (in the **⋯** menu on a phone). **edit** opens the
  text in a box in its place and saves it to Reddit; only text posts can be
  edited, and archived posts and comments can't. **delete** asks first. Without
  JavaScript both open a page that does the same. reddont asks Reddit which
  account a credential belongs to once an hour, beside the page's own request,
  so a bearer token now also needs the `identity` scope to show these, and
  `edit` to use them
- Delete or edit all your posts from the dashboard. Under **Save
  Preferences**, a red box offers **Delete all reddit posts** and **Edit all
  reddit posts**, which replaces each text post's text with what you enter,
  and **Include my comments** to do comments too. A prompt naming the Reddit
  account asks first (a page, without JavaScript). The job runs on the server
  one post or comment every two seconds, waits out Reddit's rate limits, shows
  its progress with a **Stop** button, and stops when Read-only is checked.
  A bearer token needs the `history` and `edit` scopes

### Fixed

- On a phone, red buttons whose action can't be undone, such as
  **Unsubscribe All** on the subscriptions page, showed as plain grey pills.
  They are now red, as on desktop
- Merging a pull request labeled `nightly` builds the `nightly` image again.
  From 2026-12-02 the workflow that starts that build failed before it ran,
  so labeled merges built nothing. It now runs on the merge's push to `main`

## [0.2.2] - 2026-12-09

### Added

- Comment on a post itself, not only reply to its comments. With Read-only
  unchecked, a box at the top of a post's comments posts your comment, which
  then appears first in the discussion while the box empties for another.
  Without JavaScript it goes to your comment's thread instead. Locked and
  archived posts don't show the box

### Security

- reddont no longer starts with a `JWT_SECRET_KEY` shorter than 32
  characters. Sessions are signed with that key, so anyone with an account
  holds a token from which a short key could be guessed offline, and could
  then sign in as anyone, administrators included. The log says why reddont
  stopped and how to make a key with `openssl rand -hex 32`, and never shows
  the key itself. Changing the key signs everyone out once. A key made as the
  quick start shows (64 characters), or no key at all, works as before
- The `nightly` image is built again when the scheduled scan finds a high or
  critical vulnerability with a fix in it. It was built only when a pull
  request labeled `nightly` merged, so it kept the Debian packages of its last
  build: from 2026-11-19 to 2026-12-01 it had a glibc with high advisories
  whose fix `latest` already had

## [0.2.1] - 2026-12-02

### Fixed

- Replying to a comment with a saved session cookie no longer says "Reddit
  did not confirm the action" when the reply was in fact posted. Old Reddit
  answers a new comment with its full name and its own markup rather than the
  comment itself, so reddont now reads the reply back and shows it under the
  comment, as it already did with a bearer token. If that read fails, you go
  to the reply's thread instead

## [0.2.0] - 2026-12-01

### Added

- A **Read-only** preference, checked by default for new and existing
  accounts (#138). Unchecking it lets you create text and link posts, vote on
  posts and comments, and reply to comments, always as the Reddit account
  whose session cookie or bearer token you saved; shared credentials and
  app-only tokens are only ever used for reading. `REDDONT_READ_ONLY=true`
  keeps every account read-only. Your votes show as orangered arrows, and
  replies are written in a box under the comment and appear beneath it

### Changed

- Links to Reddit inside comments and post text now open in reddont rather
  than on reddit.com: links to posts and comments open the discussion or
  comment thread, and links to communities open the community. Share links
  (`/r/<community>/s/<id>`) open their post once Reddit says which post it
  is, or the share link on Reddit if it doesn't

## [0.1.20] - 2026-11-27

### Changed

- Updated development, documentation, and CI dependencies, including
  fast-check 4.11.0 for the fuzz tests and Zensical 0.1.3 for the
  documentation build. The application's runtime dependencies are unchanged

## [0.1.19] - 2026-11-21

### Fixed

- Signing in through an OIDC provider on another site no longer loops back to
  the provider until the browser reports too many redirects (#114). The
  session cookie is now `SameSite=Lax` rather than `Strict`, so the browser
  sends it on the provider's redirect home. A link to reddont from another
  site also opens signed in, where before it started the same loop

### Security

- Creating an invite is now a form with a CSRF token rather than a link, so
  a link on another site can't create one now that the session cookie comes
  along. Every form still needs the CSRF token, whose cookie stays
  `SameSite=Strict`

## [0.1.18] - 2026-11-19

### Added

- An administrator-only **users** section after **invites** in preferences,
  with edit and delete actions. Administrators can change usernames and roles
  or reset local passwords. New accounts still join through invites or SSO
- User deletion has a confirmation page and removes the account's
  subscriptions, saved items, credentials, API key, and invites in one
  transaction. Administrators cannot delete their own account or remove the
  last administrator

### Security

- User deletion rechecks administrator access inside its transaction. A
  pending deletion is refused if another administrator revokes the acting
  account's role or deletes it during an SSO refresh

### Changed

- Expanded user-management regression coverage for concurrent account
  changes, malformed forms, username escaping, proxy trust, and rollback
  after failed writes
- Updated application and development dependencies

## [0.1.17] - 2026-11-15

### Security

- An OIDC sign-in can no longer take over an account linked to another OIDC
  identity by having the same username; it's refused. A username comes from
  `email` only when the provider marks the address verified, and never from
  the display name (`name`). Claims in the signed ID token take precedence
  over userinfo, which only fills in what the token leaves out
- Failed password sign-ins are limited per address (30) and per address and
  username (10) in 15 minutes, and logged as warnings
- `X-Forwarded-For` and `X-Forwarded-Proto` count only from a trusted proxy:
  those in `REVERSE_PROXY_WHITELIST`, now in every login mode. Without the
  list, OIDC and header login trust loopback and private-network addresses
  rather than whoever connects, who could name their own address to get
  round rate limits
- Over HTTPS the session, CSRF and OIDC cookies take the `__Host-` prefix, so
  a site on another subdomain can't set them. Everyone signs in again once
- The sign-in page and the dashboard show only their own messages: `?message=`
  names one by code, and any other text is left out
- Only administrators and an invite's creator can delete it. Before, any
  signed-in account could delete any invite. Deleting is now a form with a
  CSRF token rather than a link
- Without `JWT_SECRET_KEY`, the session key is 256 random bits from the
  system's secure generator, and startup logs a warning that sessions end on
  restart. Before, it came from `Math.random()`. Invite tokens are 128 random
  bits from the same generator, rather than 40 bits from `Math.random()`

### Fixed

- The dashboard's invite times are right when the server's time zone isn't
  UTC (`TZ`). They were read as local time, so a new invite could show as
  created hours in the future, such as `-17998s ago`

## [0.1.16] - 2026-11-15

### Added

- Comments that Reddit collapses, such as those with a comment score below
  threshold, start collapsed, with Reddit's reason beside the author, as on
  old reddit. A permalinked comment stays open, as on Reddit. Turn off
  **Collapse comments that Reddit collapses** in the preferences to open them
  all. On by default

## [0.1.15] - 2026-11-09

### Added

- An optional media proxy (#92). With `MEDIA_PROXY=stream`, browsers load
  Reddit's images and video from reddont, under `/proxy/`, instead of from
  Reddit, so Reddit sees only the instance. `MEDIA_PROXY=disk` also saves
  each file in `MEDIA_CACHE_DIR` (default: `media-cache` in the data
  directory) and serves the saved copy, deleting copies after
  `MEDIA_CACHE_HOURS` (default: 24). Off by default

## [0.1.14] - 2026-11-09

### Added

- Saved posts and comments (#87). Turn on **Enable saved posts and
  comments** in the preferences, and posts and comments offer **save**
  (beside **share** or **reddit** on desktop, in the **⋯** menu on a phone),
  then **unsave** once saved. **saved** opens them, most recent first, each
  comment under the title of its post. It sits between your username and
  **preferences** on desktop, and in the navigation drawer and account menu
  on a phone. Saves belong to the reddont account, not to Reddit, and
  turning the preference off hides them without deleting them

## [0.1.13] - 2026-11-06

### Security

- Signing in could send a browser to another site: a `?redirect=` path with
  dot segments, such as `/a/..//evil.com`, became `//evil.com` after it was
  checked. Redirect targets are now checked as a browser reads them
- An `API_WHITELIST` range with a malformed prefix length, such as
  `10.0.0.0/` with the length left out, let every address of its family reach
  the API. A malformed range now lets none through
- A post whose link isn't an http or https URL, such as `javascript:`, no
  longer gets a clickable link
- Every response sends `X-Content-Type-Options: nosniff`,
  `X-Frame-Options: DENY` and `Referrer-Policy: same-origin`, and no
  `X-Powered-By`. Other sites, dashboards included, can no longer show reddont
  in a frame, and links to other sites no longer tell them the page they came
  from
- Stored OIDC refresh tokens decrypt only with GCM's full 16-byte tag, and
  OIDC claim paths read only the claims' own properties

### Changed

- The image installs only runtime packages, without development or peer
  dependencies or the install cache, takes Debian's security updates when it
  is built, and drops privileges with util-linux's `setpriv` instead of `gosu`.
  Publishing scans each image and stops on a high or critical vulnerability
  that has a fix

### Fixed

- Saving a bearer token of nothing but quotes cleared the saved Reddit
  credential; it is now refused. A pasted `Authorization:` line with another
  scheme, such as Basic, is refused with a message instead of being saved
  empty

## [0.1.12] - 2026-11-05

### Added

- **Reddit OAuth App ID** under the dashboard's Reddit authentication, as in
  teddit's `use_reddit_oauth`: paste an installed app's ID and reddont reads
  oauth.reddit.com with the app's token, renewing it before it expires. Save
  it beside a cookie and choose which one goes first under **Try First**; when
  Reddit refuses one, reddont repeats the request with the other. An app can
  be shared with users who have no Reddit authentication, like a cookie, and
  they get its owner's order
- `USE_REDDIT_OAUTH=true` with `REDDIT_APP_ID`, teddit's settings, give the
  whole instance an OAuth app: users without their own authentication use it
  first, and everyone else falls back to it. reddont asks Reddit for its token
  at startup and logs whether it got one. **Requests use** on the dashboard
  lists the order a user's requests follow

### Fixed

- A bearer token saved as the Reddit credential was sent to www.reddit.com,
  which refuses bearer tokens; it now goes to oauth.reddit.com

## [0.1.11] - 2026-11-05

### Fixed

- Feeds and post searches failed again when using a Reddit cookie:
  old.reddit.com now blocks `/api/info.json` for cookie sessions, so reddont
  loads the posts from `/api/info.api`, which returns the same JSON

## [0.1.10] - 2026-11-04

### Fixed

- **load more comments** failed with "Could not load comments. Try again." on
  every thread when using a Reddit cookie: old.reddit.com now blocks
  `/api/morechildren.json` for cookie sessions, so reddont requests
  `/api/morechildren.api`, which returns the same comments

## [0.1.9] - 2026-11-03

### Fixed

- The home feed showed "Feed unavailable" when using a Reddit cookie:
  old.reddit.com redirects a feed of several communities to their canonical
  spelling, and reddont treated the redirect as a refusal. It now follows a
  redirect to the same kind of page on old.reddit.com and goes to the canonical
  page directly on later loads; a redirect it doesn't follow is logged with
  its location

## [0.1.8] - 2026-11-03

### Fixed

- Feeds and post searches failed when using a Reddit cookie: Reddit now blocks
  its JSON feeds and search for cookie sessions on old.reddit.com too, so
  reddont reads the order of posts from old reddit's feed and search pages and
  loads the posts from Reddit's `/api/info.json`

## [0.1.7] - 2026-10-31

### Fixed

- On desktop, a link post without a thumbnail showed a grey rectangle; it now
  shows a grey circle with a link icon, as self posts and old reddit do

## [0.1.6] - 2026-10-31

### Changed

- With a Reddit cookie, subreddit sidebars, discussions, and comment threads
  also load from old.reddit.com, so every Reddit request goes there instead of
  breaking as www.reddit.com blocks more endpoints for cookie sessions

### Fixed

- Post and community searches failed when using a Reddit cookie: www.reddit.com
  now blocks search for cookie sessions, so searches load from old.reddit.com,
  and refused searches are logged with Reddit's status
- Community search showed an error page when Reddit returned nothing; it now
  says "search failed, try again later", as post search does

## [0.1.5] - 2026-10-29

### Changed

- On phones, loading more replies shows a spinner in place of the group's icon
  instead of "Loading…" text

### Fixed

- **all** showed "Feed unavailable" when using a Reddit cookie: www.reddit.com
  now blocks that feed for cookie sessions, so feeds load from old.reddit.com,
  and refused feed requests are logged with Reddit's status

## [0.1.4] - 2026-10-23

### Fixed

- **load more comments** failed with "Could not load comments. Try again." on
  groups of more than about 6,000 replies: the request carrying their IDs
  passed the server's 100 KB body limit. That request now accepts up to 2 MB

## [0.1.3] - 2026-10-23

### Fixed

- **load more comments** failed with "Could not load comments. Try again." on
  every thread when using a Reddit cookie: www.reddit.com now blocks its
  load-more endpoint for cookie sessions, so batches load from old.reddit.com,
  and refused requests are logged with Reddit's status
- Comment pages and **continue this thread** failed with a TypeError when
  Reddit returned nothing; they now show an error page with a link to the
  thread on Reddit. Reddit returns 404 for **continue this thread** on comments
  posted since 2026-10-21

## [0.1.2] - 2026-10-19

### Fixed

- Feeds and post pages failed to load with a TypeError when a gallery post
  listed an image missing from Reddit's `media_metadata`; that image now gets a
  best-guess `.jpg` link, and a gallery with no images shows as a plain post

## [0.1.1] - 2026-10-08

### Added

- Post search offers old reddit's sort, time range, and NSFW options on the
  search page, the desktop sidebar box, and the results page; on a community's
  pages, the sidebar search starts limited to that subreddit
- Search results list matching subreddits above the posts, with join and
  search-within links, add sorted by and links from menus, and page forward
  with the same options
- A preference shares your Reddit cookie with signed-in users of the instance
  who have no saved credential; it is off by default, personal credentials take
  priority, and bearer tokens are never shared

### Changed

- The home, all, and popular feeds show only posts from the past week in all
  five sorts, keeping Reddit's order and fetching ahead to fill filtered pages;
  their time ranges stop at a week, and saved back-navigation pages expire when
  a displayed post leaves the range
- Community feeds keep older posts but put posts from the past week first on
  each page; top and controversial default to all time
- Failed feeds, including infinite-scroll pages, show a recovery page that
  explains Reddit authentication and links to its settings

### Fixed

- Going back to an infinitely scrolled feed after opening a post reloaded only
  its first page whenever the browser had not kept the feed in memory, as phones
  often do, so you lost your place; the feed now comes back with the posts
  already loaded, scrolled to where you left it
- A failed upstream search showed an error page instead of a message
- The desktop header's wordmark now shares the page name and sort tabs'
  baseline, and the search buttons match the input's height

## [0.1.0] - 2026-10-06

### Added

- Initial reddont release, including the existing client, mobile layouts, SSO,
  user preferences, PWA support, and authenticated read-only API
- RES keyboard navigation on desktop: j and k select posts and comments, x or
  Enter expands or collapses the selection, and c opens a post's comments
- RES's subreddit list under "my subreddits": filter your subscriptions, press
  Enter to open the first match, and sort by name or by when you last visited
  each one in this browser
- Desktop comment buttons for permalink, parent, and hiding child comments,
  plus "hide all child comments" on the post
- `branding/` holds the logo's SVG sources, wordmarks, one-color versions, and
  PNGs from 64 to 1024px

### Changed

- Rename the application, configuration variables, data paths, API key prefix,
  container images, and Nix package to reddont
- Publish container images from the new repository's main branch, tagged with
  both latest and the application version
- Desktop pages (768px and wider) now mirror old reddit as Reddit Enhancement
  Suite shows it: the subreddit bar with a "my subreddits" menu and your
  subscriptions, sort tabs beside the logo, ranked listings with thumbnails,
  taglines, and RES expando buttons, a sidebar with search and the
  community's description, and boxed comments with [–] toggles and OP,
  moderator, and admin badges
- "show images" switches desktop feeds to card view, and galleries step
  through their images one at a time
- On desktop, the Dark and RES Night Mode themes use RES's night mode colors
  and Light uses old reddit's
- Desktop text follows old reddit's sizes and grows on viewports wider than
  1920px; windows narrower than 900px move the sidebar below the listing
- Desktop pages use old reddit's Verdana and Arial fonts, so the Inter web font
  is no longer loaded from rsms.me
- Feeds number posts across pages, and the home feed's next page stays on home
- reddont has a logo, a speech bubble holding a slashed R. It is the browser
  tab icon, the desktop header logo, and the icon of the installed app and the
  documentation site, replacing the generated letter icons

### Removed

- The "Classic RES-style Layout" preference; old reddit is now the desktop
  layout for everyone
- The generated `/icon-<size>.png` images; app icons are static files under
  `/icons/`

### Fixed

- Load more comments loads a batch of sibling comments and their replies
  instead of stopping after one comment's subtree
- Next and previous links in the single comment thread pointed at list
  positions instead of comments, and its header showed you as logged out
- App icons were SVG files served under .png names, which iOS does not accept
  for home screen icons; they are now PNGs, with maskable versions for Android
  launchers

### Security

- The infinite-scroll script placed request values inside JavaScript strings,
  so a crafted link could run script; it now reads them from data attributes

## Inherited project history

The entries below describe development before reddont 0.1.0.

## Previously unreleased

### Changed

- Phone-width layout (below 768px) now mirrors reddit's mobile web: header with
  a navigation drawer, subreddit banner and community header with Join and
  Feed/About tabs, reddit-style post cards (author or community avatar, flair,
  link URL, thumbnail badge, vote/comment/share pills), media letterboxed into a
  square over a blurred backdrop, a "Find anything" search bar on the home feed,
  and threaded comments with avatars, OP/MOD labels, and thread connectors
- Phones render in the system font, as reddit does; Inter now loads only on
  desktop
- Stickied moderator comments start collapsed on phones
- Feed and comment requests ask reddit for `sr_detail`, so community icons need
  no extra requests

Desktop rendering is unchanged.

## [0.3.0] - 2026-08-07

### Added

- Per-user API keys, generated, rotated, and revoked from the dashboard, that
  authenticate a read-only `/api/v1` surface without a browser session
- API requests reuse the key owner's stored Reddit credential (burner bearer
  token or cookie), so automations share reddont's authenticated session instead
  of hitting Reddit anonymously
- `/api/v1` endpoints for subreddit listings, the subscription home feed,
  comment threads, search, subreddit metadata, and subscriptions, each available
  as an Atom feed shaped like Reddit's own `.rss`, as normalized JSON, or as
  Reddit's raw listing JSON via `?raw=1`
- `API_WHITELIST` gates the API by source address (the direct TCP peer, never
  `X-Forwarded-For`), defaulting to loopback only, and accepting plain IPs, IPv4
  and IPv6 CIDR ranges, `off`, or `*`
- `API_RATE_LIMIT` gives the API its own request budget (default 600 per 15
  minutes), keyed on the same peer address as the whitelist so a forwarded
  header cannot rotate around it
- API keys supplied as `?api_key=` are redacted from logs, error messages, and
  the Atom `rel="self"` link so they do not persist in feed readers
- Database migration: add-api-key-column

## [0.2.4] - 2026-07-31

### Fixed

- Detect link posts that Reddit returns without a `post_hint`, so posts with no
  thumbnail render a clickable external-link glyph instead of an empty gray
  placeholder and regain their external-link action chip
- Added a hover and keyboard-focus state to the thumbnail-less link preview so
  it reads as interactive

## [0.2.3] - 2026-07-31

### Added

- Added RES-style discussion thumbnails for Reddit text posts: the main glyph
  opens the full post while a small expando toggles a formatted inline preview
- Added responsive, keyboard-accessible text previews to compact feeds, search
  results, crossposts, and posts loaded by infinite scroll

### Fixed

- Decode self-text in compact listings and nested crossposts so inline previews
  render formatted content instead of encoded markup

## [0.2.2] - 2026-07-30

### Fixed

- Fixed expanded Reddit videos failing in Vivaldi and Chromium-based mobile
  browsers that advertise unusable native HLS support
- Initialize DASH before expanded playback to retain audio, with automatic MP4
  recovery when adaptive playback fails
- Release the thumbnail decoder while a mobile video is expanded and restore
  thumbnail playback when it is closed
- Explicitly play only visible video thumbnails, pause offscreen videos, and
  initialize thumbnails added by infinite scroll
- Retry thumbnail playback with Reddit's alternate MP4 when the preferred
  quality cannot be decoded
- Keep cross-origin media and byte-range requests out of the app service
  worker's HTML/offline cache path

## [0.2.1] - 2026-07-30

### Changed

- Renamed the personalized subscription feed heading from `reddont` to `home`

## [0.2.0] - 2026-07-30

### Added

- Reddit-inspired responsive feed with right-aligned thumbnails, compact post
  metadata, action chips, and full-width expanded media
- Responsive app navigation and compact feed sorting/view controls
- Per-user Reddit auth settings in the dashboard for bearer tokens or cookie headers
- Add /r/popular link to navigation menu (next to /r/all)
- High-resolution thumbnail support using Reddit preview images (like RES)
  - Uses preview.images API for 640x640+ quality instead of low-res 70x70 thumbnails
  - User preference toggle in dashboard (enabled by default)
  - Low-bandwidth option available by disabling high-res thumbnails
- New database migration for `highResThumbnails` user preference

### Changed

- Updated light, dark, and automatic themes to use Reddit-inspired colors
- Centered the feed on desktop while keeping posts edge-to-edge on mobile
- Kept the optional classic layout compact on desktop without breaking expanded
  media
- Updated `postThumbnail()` function to accept user preference parameter
- Enhanced navigation header to include popular subreddit access
- Improved image quality across all post listings

### Fixed

- Fixed expanded videos breaking after Android browsers entered fullscreen
- Prepare HLS/DASH before mobile playback and automatically restore the fallback
  MP4 when DASH playback fails
- Fixed compact expanded media rendering beside and underneath post text instead
  of in a full-width row
- Pause expanded videos when their post is collapsed
- Video preview quality in compact view now uses fallback_url (full quality) instead of scrubber_url (low quality)
- Video previews now respect the same `highResThumbnails` user preference toggle
  - High-res enabled: uses fallback_url (full quality MP4)
  - High-res disabled: uses scrubber_url (low quality for bandwidth savings)
- Removed hardcoded 100px x 100px dimensions from video preview, now responsive via CSS

### Technical

- Added keyboard-accessible thumbnail expansion and semantic navigation markup
- Added local DASH playback support with a mobile-safe MP4 fallback
- Database migration: add-reddit-auth-headers-column
- Database migration: add-high-res-thumbnails-column
