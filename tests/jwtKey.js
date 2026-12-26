const { call } = require("./bridge");

module.exports = {
	MIN_JWT_KEY_LENGTH: call("jwt.min_length"),
	resolveJwtKey: (env) => call("jwt.resolve", env.JWT_SECRET_KEY),
};
