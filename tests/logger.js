// reddont's log lines, as the bridge passes them on, for tests to listen to.
const { call } = require("./bridge");

const logger = {};
for (const [level, print] of Object.entries({ debug: "log", info: "log", warn: "error", error: "error" })) {
	logger[level] = (...args) => {
		const line = call("logger.line", level, args);
		if (line !== null) console[print](line);
	};
}

module.exports = logger;
