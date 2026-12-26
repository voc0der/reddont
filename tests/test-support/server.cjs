// Starts a fixture script as an isolated reddont process for route tests. Each
// server gets a marked, empty temporary data directory and no environment
// beyond PATH and the settings a test passes.
const { Database } = require("bun:sqlite");
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const toolEnv = require("./tool-env.cjs");

async function startServer(script, marker, env = {}) {
	const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), `reddont-${marker}-`));
	fs.writeFileSync(path.join(dataDir, `.${marker}`), "Disposable test data");
	const child = spawn(process.execPath, ["run", "--no-env-file", path.join(__dirname, script)], {
		env: {
			...toolEnv,
			REDDONT_DATA_DIR: dataDir,
			REDDONT_PORT: "0",
			HTTP_BINDING: "127.0.0.1",
			REDDONT_DISABLE_SSL: "true",
			LOG_LEVEL: "info",
			RATE_LIMIT: "1000",
			...env,
		},
		stdio: ["ignore", "pipe", "pipe"],
	});
	let log = "";
	const baseUrl = await new Promise((resolve, reject) => {
		const timeout = setTimeout(() => reject(new Error(`Startup timed out: ${log}`)), 10000);
		const read = (chunk) => {
			log += chunk;
			const match = log.match(/HTTP server started on port (\d+)/);
			if (match) {
				clearTimeout(timeout);
				resolve(`http://127.0.0.1:${match[1]}`);
			}
		};
		child.stdout.on("data", read);
		child.stderr.on("data", read);
		child.once("error", (error) => {
			clearTimeout(timeout);
			reject(error);
		});
		child.once("exit", (code) => {
			clearTimeout(timeout);
			reject(new Error(`Server exited ${code}: ${log}`));
		});
	});

	return {
		baseUrl,
		dataDir,
		// Everything the server has logged so far.
		log: () => log,
		// Resolves once the log holds `text`; a line can arrive just after
		// the response it was written for.
		async waitForLog(text) {
			for (let i = 0; i < 100 && !log.includes(text); i++) {
				await new Promise((resolve) => setTimeout(resolve, 50));
			}
			if (!log.includes(text)) throw new Error(`The server never logged ${JSON.stringify(text)}`);
		},
		requests() {
			const file = path.join(dataDir, "requests.jsonl");
			if (!fs.existsSync(file)) return [];
			return fs.readFileSync(file, "utf8").trim().split("\n").filter(Boolean).map(JSON.parse);
		},
		async stop() {
			if (child.exitCode === null) {
				const exited = new Promise((resolve) => child.once("exit", resolve));
				child.kill();
				await exited;
			}
			fs.rmSync(dataDir, { recursive: true, force: true });
		},
	};
}

// Reads Set-Cookie headers into { name: { value, attributes } }.
function responseCookies(response) {
	const cookies = {};
	for (const header of response.headers.getSetCookie()) {
		const [pair, ...attributes] = header.split(";").map((part) => part.trim());
		const separator = pair.indexOf("=");
		cookies[pair.slice(0, separator)] = {
			value: pair.slice(separator + 1),
			attributes: attributes.map((attribute) => attribute.toLowerCase()),
		};
	}
	return cookies;
}

// Makes one kind of write to a test server's database fail, as a full disk or a
// damaged table would, until `run` finishes. Reads still work.
async function withFailingWrites(dataDir, operation, table, run) {
	const db = new Database(path.join(dataDir, "reddont.db"));
	db.run(`CREATE TRIGGER simulated_failure BEFORE ${operation} ON ${table} BEGIN SELECT RAISE(ABORT, 'simulated write failure'); END`);
	try {
		return await run();
	} finally {
		db.run("DROP TRIGGER simulated_failure");
		db.close();
	}
}

// Holds an exclusive lock on a test server's database until `run` finishes, so
// the server's queries fail with "database is locked".
async function withLockedDatabase(dataDir, run) {
	const db = new Database(path.join(dataDir, "reddont.db"));
	// The server may be mid-write, so wait for its lock instead of failing at once.
	db.run("PRAGMA busy_timeout = 5000");
	db.run("BEGIN EXCLUSIVE");
	try {
		return await run();
	} finally {
		db.run("ROLLBACK");
		db.close();
	}
}

// Holds one kind of work, such as hashing a password, once the request has got
// to it, makes a change meanwhile, and then lets it go on.
async function whilePaused(dataDir, operation, startRequest, change) {
	const pause = path.join(dataDir, `${operation}.pause`);
	const waiting = path.join(dataDir, `${operation}.waiting`);
	fs.writeFileSync(pause, "Pause the next operation");
	const pending = startRequest();
	let response;
	try {
		const deadline = Date.now() + 3000;
		while (!fs.existsSync(waiting)) {
			if (Date.now() > deadline) throw new Error(`Request never paused at ${operation}`);
			await Bun.sleep(10);
		}
		await change();
	} finally {
		fs.rmSync(pause, { force: true });
		try {
			response = await pending;
		} finally {
			fs.rmSync(waiting, { force: true });
		}
	}
	return response;
}

module.exports = { responseCookies, startServer, whilePaused, withFailingWrites, withLockedDatabase };
