// Links in Reddit's comment and post HTML that point at Reddit itself open
// the same thing in reddont: a post, a comment thread, a community, or a
// share link, which /r/:subreddit/s/:shareId resolves. Reddit's own relative
// links (/r/x/comments/...) map the same way; every other link is untouched.
const REDDIT_HOST = /^(?:[a-z0-9-]+\.)*reddit\.com$/;
// /r/x/comments/id/slug/comment_id, also /comments/id/_/comment_id and
// /r/x/comments/id/comment/comment_id as new reddit writes them.
const POST_PATH =
	/^\/(?:(?:r|u|user)\/[^/]+\/)?comments\/([a-z0-9]+)(?:\/[^/]*(?:\/([a-z0-9]+))?)?\/?$/i;
const SHARE_PATH = /^\/r\/([a-z0-9_]{1,21})\/s\/([a-z0-9]{1,32})\/?$/i;
const COMMUNITY_PATH = /^\/r\/([a-z0-9_]{1,21}(?:\+[a-z0-9_]{1,21})*)\/?$/i;

// The reddont path for a link to Reddit, or null. Paths hold only letters,
// digits, _, + and /, so they are safe inside an HTML attribute.
function localRedditPath(href) {
	let url;
	try {
		url = new URL(String(href).replaceAll("&amp;", "&"), "https://www.reddit.com");
	} catch {
		return null;
	}
	if (url.protocol !== "https:" && url.protocol !== "http:") return null;
	if (url.hostname === "redd.it") {
		const short = /^\/([a-z0-9]+)\/?$/i.exec(url.pathname);
		return short ? `/comments/${short[1]}` : null;
	}
	if (!REDDIT_HOST.test(url.hostname)) return null;
	const post = POST_PATH.exec(url.pathname);
	if (post) {
		return post[2] ? `/comments/${post[1]}/comment/${post[2]}` : `/comments/${post[1]}`;
	}
	const share = SHARE_PATH.exec(url.pathname);
	if (share) return `/r/${share[1]}/s/${share[2]}`;
	const community = COMMUNITY_PATH.exec(url.pathname);
	return community ? `/r/${community[1]}` : null;
}

// Rewrites each anchor's href in Reddit's rendered HTML (body_html,
// selftext_html) that localRedditPath maps.
function localizeRedditLinks(html) {
	if (typeof html !== "string") return html;
	return html.replace(
		/(<a\s+(?:[^>]*?\s)?href=")([^"]*)"/gi,
		(anchor, start, href) => `${start}${localRedditPath(href) ?? href}"`,
	);
}

module.exports = { localRedditPath, localizeRedditLinks };
