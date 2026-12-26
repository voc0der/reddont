// Starts reddont itself with this process's environment and output, for as long
// as this process runs. What it asks the internet goes to this process's
// `fetch`, which fixtures replace, unless REDDONT_TEST_UPSTREAM names a server.
const { spawn } = require("node:child_process");
const path = require("node:path");
const { target, upstreamUrl } = require("./bridge");
const { timing } = require("./redditCleanup");

const server = spawn(path.join(target, "reddont"), process.argv.slice(2), {
	env: {
		...process.env,
		REDDONT_TEST_UPSTREAM: process.env.REDDONT_TEST_UPSTREAM || upstreamUrl(),
		REDDONT_TEST_CLEANUP_TIMING: `${timing.intervalMs},${timing.rateLimitedMs}`,
	},
	stdio: "inherit",
});
server.on("exit", (code) => process.exit(code ?? 1));
for (const signal of ["SIGINT", "SIGTERM"]) process.on(signal, () => server.kill(signal));
