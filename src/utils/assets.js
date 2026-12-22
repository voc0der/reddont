// Addresses for the stylesheets and scripts pages load. Each carries a hash of
// the file's contents, so a browser can keep the file for good: a changed file
// has a new address. Without one, every page asked about every file again.
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");

const KEPT = "public, max-age=31536000, immutable";

// `roots` maps a URL prefix to the folder served there, longest prefix first.
function createAssets(roots) {
	const versions = new Map();

	// A file edited while reddont runs, such as a custom theme, gets a new
	// version, as its time or size changes. Both come from the opened file, so
	// they belong to the contents read even if the file is replaced meanwhile.
	function fileVersion(file) {
		const opened = fs.openSync(file, "r");
		try {
			const { mtimeMs, size } = fs.fstatSync(opened);
			const known = versions.get(file);
			if (known && known.mtimeMs === mtimeMs && known.size === size) return known.version;
			const version = createHash("sha256").update(fs.readFileSync(opened)).digest("hex").slice(0, 12);
			versions.set(file, { mtimeMs, size, version });
			return version;
		} finally {
			fs.closeSync(opened);
		}
	}

	return {
		// The address to load `url` from; unchanged when there's no such file.
		assetUrl(url) {
			const [prefix, dir] = roots.find(([start]) => url.startsWith(start));
			try {
				return `${url}?v=${fileVersion(path.join(dir, url.slice(prefix.length)))}`;
			} catch {
				return url;
			}
		},
		// express.static's setHeaders. Only the current version's address may be
		// kept: an old page's address serves the new contents.
		setHeaders(res, file) {
			const { v } = res.req.query;
			if (typeof v === "string" && v === fileVersion(file)) res.set("Cache-Control", KEPT);
		},
	};
}

module.exports = { createAssets };
