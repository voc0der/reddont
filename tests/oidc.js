const { call, callAsync } = require("./bridge");

module.exports = {
	decryptRefreshToken: (stored) => call("oidc.decrypt", stored),
	encryptRefreshToken: (token) => call("oidc.encrypt", token),
	extractGroupsFromClaims: (claims) => call("oidc.groups", claims),
	getAuthorizationUrl: async () => call("oidc.start"),
	handleCallback: ({ query }, checks = {}) => callAsync("oidc.finish", query, checks),
	initializeOIDC: ({ jwtKey } = {}) => callAsync("oidc.initialize", jwtKey ?? process.env.JWT_SECRET_KEY ?? ""),
	isAdminFromClaims: (claims, groups) => call("oidc.admin", claims, groups),
	isAllowedByGroups: (groups) => call("oidc.allowed", groups),
	isOIDCEnabled: () => call("oidc.enabled"),
	refreshAccessToken: (userId) => callAsync("oidc.refresh", userId),
	resolveUsernameFromClaims: (claims) => call("oidc.username", claims),
};
