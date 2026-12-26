const { call, callAsync, callWith } = require("./bridge");

module.exports = {
	MEDIA_HOSTS: call("media.hosts"),
	mediaContentType: (type) => call("media.type", type),
	mediaProxyConfig: (env, dataDir) => callWith(env, "media.config", dataDir),
	proxiedMediaUrl: (url) => call("media.proxied", url),
	// Sweeps now and hourly in this process; false when files are kept.
	scheduleMediaCacheSweeps: (cacheDir, hours) => call("media.schedule", cacheDir, hours),
	// Serves the proxy alone, and says on which port.
	serveMediaProxy: (options) => callAsync("media.serve", options),
	sweepMediaCache: async (cacheDir, maxAgeMs, now = Date.now()) => call("media.sweep", cacheDir, maxAgeMs, now),
	upstreamMediaUrl: (requestUrl) => call("media.upstream", requestUrl),
};
