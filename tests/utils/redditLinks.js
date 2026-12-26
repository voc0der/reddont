const { call } = require("../bridge");

module.exports = {
	localRedditPath: (href) => call("links.local", href),
	localizeRedditLinks: (html) => call("links.localize", html),
};
