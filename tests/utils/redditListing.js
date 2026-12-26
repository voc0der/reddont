const { call, callAsync, callback } = require("../bridge");

// `getPage` answers for Reddit, and `now` is in seconds.
const browserListing = (getPage, query, recentOnly, now) =>
	callAsync("listing.browser", callback(getPage), call("listing.parse", query, recentOnly), recentOnly, now);

module.exports = {
	browserListing,
	isRecentFeed: (subreddit) => call("listing.is_recent", subreddit),
	parseFeedQuery: (query, recentOnly) => call("listing.parse", query, recentOnly),
	recentListing: (getPage, query, now) => browserListing(getPage, query, true, now),
};
