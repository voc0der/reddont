// Runs the real app for a browser check, with a temporary database and a
// fixture in place of Reddit. The app itself has no demo mode: it is built with
// the test-hooks feature, which sends each request for the internet here.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHmac, randomBytes } from "node:crypto";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

export const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

/** Builds the app, and gives the path of the program. */
async function build() {
	const args = ["build", "--locked", "--features", "test-hooks", "--message-format", "json-render-diagnostics"];
	const cargo = spawn("cargo", args, { cwd: ROOT, stdio: ["ignore", "pipe", "inherit"] });
	const exited = new Promise((done, fail) => {
		cargo.once("error", fail);
		cargo.once("close", done);
	});
	let output = "";
	cargo.stdout.setEncoding("utf8").on("data", (chunk) => { output += chunk; });
	assert.equal(await exited, 0, "cargo build failed");
	const messages = output.trim().split("\n").map((line) => JSON.parse(line));
	return messages.findLast(({ executable }) => executable).executable;
}

/** Answers the app's requests with `respond(url, request)`, which gives a
 * Response or throws for a request the fixture doesn't expect. */
async function startInternet(respond, unexpected) {
	const internet = createServer(async (incoming, outgoing) => {
		let description = "";
		for await (const chunk of incoming.setEncoding("utf8")) description += chunk;
		const request = JSON.parse(description);
		try {
			const response = await respond(new URL(request.url), request);
			outgoing.writeHead(response.status, Object.fromEntries(response.headers));
			outgoing.end(Buffer.from(await response.arrayBuffer()));
		} catch (error) {
			unexpected.push(error.message);
			outgoing.writeHead(599, { "x-test-upstream-error": encodeURIComponent(error.message) });
			outgoing.end();
		}
	});
	await new Promise((done) => internet.listen(0, "127.0.0.1", done));
	return internet;
}

/** The address the app says it listens on. */
function address(server, log) {
	return new Promise((done, fail) => {
		const timer = setTimeout(() => fail(new Error(`App startup timed out.\n${log.text}`)), 20000);
		const settle = (finish, value) => { clearTimeout(timer); finish(value); };
		server.once("error", (error) => settle(fail, error));
		server.once("exit", (code) => settle(fail, new Error(`App exited (${code}).\n${log.text}`)));
		const read = (chunk) => {
			log.text += chunk;
			const port = log.text.match(/HTTP server started on port (\d+)/)?.[1];
			if (port) settle(done, `http://127.0.0.1:${port}`);
		};
		server.stdout.on("data", read);
		server.stderr.on("data", read);
	});
}

/** Starts the app with these users, each a row of the users table with an
 * optional list of `subscriptions`. `now` stops its clock at that time. */
export async function startApp({ users, respond, now }) {
	const program = await build();
	const folder = await mkdtemp(join(tmpdir(), "reddont-browser-"));
	const secret = randomBytes(32).toString("hex");
	const unexpected = [];
	const log = { text: "" };
	const internet = await startInternet(respond, unexpected);
	// Deliberately do not inherit application settings.
	const server = spawn(program, {
		cwd: ROOT,
		env: {
			PATH: process.env.PATH,
			TZ: "UTC",
			REDDONT_DATA_DIR: folder,
			REDDONT_PORT: "0",
			HTTP_BINDING: "127.0.0.1",
			JWT_SECRET_KEY: secret,
			REDDONT_DISABLE_SSL: "true",
			LOG_LEVEL: "info",
			RATE_LIMIT: "1000",
			REDDONT_TEST_UPSTREAM: `http://127.0.0.1:${internet.address().port}/`,
			...(now && { REDDONT_TEST_CLOCK: String(now) }),
		},
		stdio: ["ignore", "pipe", "pipe"],
	});

	let stopped;
	const stop = () => {
		stopped ??= (async () => {
			if (server.pid && server.exitCode === null && server.signalCode === null) {
				await new Promise((done) => {
					const timer = setTimeout(() => server.kill("SIGKILL"), 5000);
					server.once("exit", () => { clearTimeout(timer); done(); });
					server.kill("SIGTERM");
				});
			}
			internet.close();
			internet.closeAllConnections();
			await rm(folder, { recursive: true, force: true });
		})();
		return stopped;
	};

	try {
		const base = await address(server, log);
		const db = new DatabaseSync(join(folder, "reddont.db"));
		for (const [index, { subscriptions = [], ...user }] of users.entries()) {
			const columns = Object.keys(user);
			db.prepare(`INSERT INTO users (id, ${columns.join(", ")}) VALUES (?, ${columns.map(() => "?").join(", ")})`)
				.run(index + 1, ...Object.values(user));
			for (const subreddit of subscriptions) {
				db.prepare("INSERT INTO subscriptions (user_id, subreddit) VALUES (?, ?)").run(index + 1, subreddit);
			}
		}
		db.close();

		/** A signed-in session of the user with this name, as a browser cookie. */
		const session = (username) => {
			const id = users.findIndex((user) => user.username === username) + 1;
			assert(id, `No user is called ${username}`);
			const iat = Math.floor((now ?? Date.now()) / 1000);
			const encode = (part) => Buffer.from(JSON.stringify(part)).toString("base64url");
			const content = `${encode({ alg: "HS256", typ: "JWT" })}.${encode({ id, username, iat, exp: iat + 3600 })}`;
			const signature = createHmac("sha256", secret).update(content).digest("base64url");
			return { name: "auth_token", value: `${content}.${signature}`, url: base, httpOnly: true, sameSite: "Strict" };
		};
		return { base, folder, log, session, stop, unexpected };
	} catch (error) {
		await stop();
		throw error;
	}
}
