const { call } = require("../bridge");

function createAssets(roots) {
	const id = call("assets.new", roots);
	return {
		assetUrl: (url) => call("assets.url", id, url),
		// The Cache-Control for a file asked for with this ?v=.
		cacheControl: (file, version) => call("assets.cache_control", id, file, version),
	};
}

module.exports = { createAssets };
