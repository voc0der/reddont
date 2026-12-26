// Calls reddont's Rust functions from the tests (tests/bridge/src is the other
// side), and answers the requests they send to the internet with the test's own
// `fetch`.
const { CString, dlopen, FFIType, ptr } = require("bun:ffi");
const path = require("node:path");

const target = process.env.REDDONT_TEST_TARGET || path.join(__dirname, "../../target/debug");
const library = path.join(target, `libreddont_test_bridge.${process.platform === "darwin" ? "dylib" : "so"}`);

let native;
function load() {
	native ??= dlopen(library, {
		reddont_call: { args: [FFIType.ptr], returns: FFIType.ptr },
		reddont_result: { args: [FFIType.u64], returns: FFIType.ptr },
		reddont_free: { args: [FFIType.ptr], returns: FFIType.void },
		reddont_save_coverage: { args: [], returns: FFIType.void },
	}).symbols;
	return native;
}

// Passes log lines on to the logger, where tests listen for them.
function answerOf(pointer) {
	const answer = JSON.parse(new CString(pointer));
	load().reddont_free(pointer);
	const logger = require("../logger");
	for (const { level, args } of answer.logs) logger[level](...args);
	return answer;
}

function valueOf(answer) {
	if ("error" in answer) throw new Error(answer.error);
	return answer.value;
}

// Half a surrogate pair can't be sent, as it can't be in a request.
const wellFormed = (_key, value) => (typeof value === "string" ? value.toWellFormed() : value);

function send(name, args, env) {
	const settings = { ...env, REDDONT_TEST_UPSTREAM: upstreamUrl() };
	const request = JSON.stringify({ name, args, env: settings, now: Date.now() }, wellFormed);
	return answerOf(load().reddont_call(ptr(Buffer.from(`${request}\0`))));
}

// Calls a function that answers at once.
function call(name, ...args) {
	return valueOf(send(name, args, process.env));
}

// The same with these settings alone.
function callWith(env, name, ...args) {
	return valueOf(send(name, args, env));
}

// Functions of the test's that Rust calls, by the address it sends their
// arguments to.
const callbacks = new Map();
function callback(run) {
	const address = `callback:${callbacks.size}`;
	callbacks.set(address, run);
	return address;
}

// The test's stand-in for the internet, as requests reach it from Rust.
let upstream;
function upstreamUrl() {
	upstream ??= Bun.serve({
		port: 0,
		hostname: "127.0.0.1",
		idleTimeout: 0,
		async fetch(request) {
			const { url, body, ...options } = await request.json();
			if (callbacks.has(url)) return Response.json((await callbacks.get(url)(JSON.parse(body))) ?? null);
			if (body !== null) {
				const isForm = options.headers["Content-Type"]?.startsWith("application/x-www-form-urlencoded");
				options.body = isForm ? new URLSearchParams(body) : body;
			}
			options.signal = request.signal;
			try {
				return await globalThis.fetch(url, options);
			} catch (error) {
				return new Response(null, { status: 599, headers: { "x-test-upstream-error": encodeURIComponent(error.message) } });
			}
		},
	});
	upstream.unref();
	return `http://127.0.0.1:${upstream.port}/`;
}

// Calls a function that waits for something, such as Reddit.
async function callAsync(name, ...args) {
	let answer = send(name, args, process.env);
	while ("pending" in answer) {
		await Bun.sleep(1);
		answer = answerOf(load().reddont_result(answer.pending));
	}
	return valueOf(answer);
}

// Gives servers running in this process the settings as they are now.
function syncSettings() {
	valueOf(send("env.sync", [], process.env));
}

// Log lines written since the last call.
function readLogs() {
	call("env.sync");
}

// Writes what a coverage run has counted. Bun ends without the exit handlers
// that would do it.
function saveCoverage() {
	load().reddont_save_coverage();
}
if (process.env.LLVM_PROFILE_FILE) process.on("exit", saveCoverage);

module.exports = { call, callAsync, callWith, callback, readLogs, saveCoverage, syncSettings, target, upstreamUrl };
