const { call } = require("../bridge");

async function readListingPage(html) {
	const page = call("pages.read", html);
	return page && { ...page, communities: new Map(Object.entries(page.communities)) };
}

module.exports = { readListingPage };
