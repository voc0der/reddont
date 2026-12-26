const { call } = require("../bridge");

module.exports = {
	parseSearchQuery: (query) => call("search.parse", query),
	// A link to the search with some options changed, from its first page.
	searchHref: (search, changes, view = "compact") =>
		call("search.href", { ...call("search.first_page", search), ...changes }, view),
	searchRequestOptions: (search) => call("search.options", search),
};
