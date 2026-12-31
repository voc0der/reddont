# Features

reddont brings Reddit's public feeds and discussions into an interface you
host yourself. Browsing requires a local reddont account or SSO; connecting
a Reddit account is optional.

## Reading

- A desktop layout modeled on old reddit with Reddit Enhancement Suite,
  including RES keyboard navigation, and reddit's mobile layout on phones.
- Compact listings, or card view with every post's media opened in place.
- Home feed built from your subscriptions, with shortcuts to popular and all.
- Subreddit and post search, sorting, and pagination.
- [Reddit links open in reddont](usage/browsing.md#search-and-paging) when pasted into a search box.
- Optional infinite scrolling.
- Optional saved posts and comments, kept in your reddont account.
- Inline text, image, gallery, and video previews, including crossposts.
- Collapsible comments and single-comment thread views.
- Hidden spoiler and adult-content previews, with an adult-thumbnail preference.

See [browsing and subscriptions](usage/browsing.md).

## Personal preferences

- System, light, dark, and RES night themes.
- High-resolution thumbnails that can be disabled to reduce bandwidth.
- Installable Progressive Web App with an offline fallback page.
- Per-user Reddit cookie or bearer-token settings for upstream requests.
- Read-only by default, with optional [posting, voting, replies, and editing or deleting your own posts and comments](usage/browsing.md#post-vote-and-reply) using your own Reddit account.
- [Delete or edit all of a burner account's posts](usage/preferences.md#delete-or-edit-all-your-posts), and optionally its comments, from the dashboard.

See [preferences and credentials](usage/preferences.md) and
[installing the app](usage/pwa.md).

## Running an instance

- SQLite storage in one persistent data directory.
- First-account administrator setup, followed by invite-only registration.
- OpenID Connect with PKCE and group-based access controls.
- Remote header authentication through a trusted proxy.
- HTTP or direct HTTPS, with configurable request limits.
- An optional media proxy, so browsers load Reddit's images and video from
  the instance instead of from Reddit.
- Docker images for Linux amd64 and arm64.

See [Docker and storage](deployment/docker.md),
[accounts](administration/accounts.md), and [SSO](administration/sso.md).

## Feeds and automation

Each user can generate a personal API key. The read-only API provides JSON
and Atom feeds for posts, comments, home subscriptions, and searches. API
access also has a source-address allowlist and its own request limit.

See the [API reference](reference/api.md).

## Boundaries

Subscriptions and saves are stored locally. You can copy subscriptions from
your Reddit account when you choose, but nothing synchronizes by itself or
changes them on Reddit. Browsing and writing depend on
Reddit being reachable: upstream restrictions, expired credentials, and
rate limits can interrupt feeds or media.

The client is not an anonymity proxy. Outbound links and media hosted outside
Reddit, such as Imgur's, are fetched directly by your browser, and so is
Reddit's own media unless the instance turns on the
[media proxy](reference/environment.md#media). The PWA's cache is not a
complete offline archive.
