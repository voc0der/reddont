// Runs every test and measures the lines they cover: the server's Rust with
// LLVM's instrumentation, and the browser's scripts in src/public with
// Istanbul's. Fails below 100%. See docs/development/coverage.md.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { cp, mkdir, mkdtemp, readFile, readdir, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createCoverageMap } from "istanbul-lib-coverage";
import { createInstrumenter } from "istanbul-lib-instrument";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const reportDir = join(root, "coverage/unit");
const rawDir = join(reportDir, "raw");
const updateBadge = process.argv.includes("--update-badge");
if (process.argv.slice(2).some((arg) => arg !== "--update-badge")) {
	throw new Error("Usage: bun run coverage [--update-badge]");
}

// Only in builds for the test suite, which it lets stand in for Reddit.
const NOT_MEASURED = new Set(["src/test_hooks.rs"]);

async function sourceFiles(dir, extension) {
	const entries = await readdir(join(root, dir), { recursive: true, withFileTypes: true });
	return entries
		.filter((entry) => entry.isFile() && entry.name.endsWith(extension))
		.map((entry) => relative(root, join(entry.parentPath, entry.name)).replaceAll("\\", "/"))
		.filter((name) => !NOT_MEASURED.has(name))
		.sort();
}

function badgeUrl(percent) {
	const color = percent >= 80 ? "brightgreen" : percent >= 60 ? "yellow" : "red";
	return `https://img.shields.io/badge/coverage-${percent.toFixed(2)}%25-${color}`;
}

function start(command, options) {
	return Bun.spawn(command, { cwd: root, stdout: "inherit", stderr: "inherit", ...options });
}

async function run(what, command, options) {
	assert.equal(await start(command, options).exited, 0, `${what} failed; the coverage badge was not updated`);
}

// Cargo's settings for an instrumented build, kept apart from the usual one.
async function cargoEnvironment() {
	const env = { ...process.env, CARGO_TARGET_DIR: join(root, "target/coverage") };
	const shown = Bun.spawnSync(["cargo", "llvm-cov", "show-env"], { cwd: root, env });
	assert(shown.success, `cargo-llvm-cov is needed (cargo install --locked cargo-llvm-cov):\n${shown.stderr}`);
	for (const line of shown.stdout.toString().trim().split("\n")) {
		const [, name, value] = line.match(/^(\w+)=(.*)$/);
		env[name] = value.replace(/^'(.*)'$/, "$1");
	}
	return env;
}

// Each line's count by file, from LLVM's report. A file's own unit tests, at
// its end, aren't application code.
async function rustLines(lcov) {
	const files = {};
	for (const record of lcov.split("end_of_record")) {
		const path = record.match(/^SF:(.*)$/m)?.[1];
		const name = path && relative(root, path).replaceAll("\\", "/");
		if (!name?.startsWith("src/") || NOT_MEASURED.has(name)) continue;
		const source = (await readFile(path, "utf8")).split("\n");
		const tests = source.findIndex((line, index) => line === "#[cfg(test)]" && /^(pub )?mod tests \{$/.test(source[index + 1]));
		const lines = [...record.matchAll(/^DA:(\d+),(\d+)/gm)].map(([, line, count]) => [Number(line), Number(count)]);
		files[name] = Object.fromEntries(lines.filter(([line]) => tests === -1 || line <= tests));
	}
	return files;
}

const workDir = await mkdtemp(join(tmpdir(), "reddont-coverage-"));
try {
	await rm(reportDir, { recursive: true, force: true });
	await mkdir(rawDir, { recursive: true });
	const cargoEnv = await cargoEnvironment();
	// Counts left from other source, or from the last run, would be added in.
	await run("Cleaning", ["cargo", "llvm-cov", "clean", "--workspace"], { env: cargoEnv, stderr: "ignore" });
	await run("Building", ["cargo", "build", "--locked", "--workspace", "--features", "test-hooks"], { env: cargoEnv });
	await run("Building the unit tests", ["cargo", "test", "--locked", "--lib", "--no-run"], { env: cargoEnv });

	// The suite runs in a disposable copy, whose browser scripts count their
	// lines. The checkout itself is never instrumented.
	for (const name of ["src", "tests", "package.json"]) await cp(join(root, name), join(workDir, name), { recursive: true });
	await cp(join(root, "dev/test-coverage/preload.cjs"), join(workDir, "preload.cjs"));
	await symlink(join(root, "node_modules"), join(workDir, "node_modules"), "dir");
	const scripts = await sourceFiles("src/public", ".js");
	const browser = createCoverageMap({});
	for (const name of scripts) {
		const instrumenter = createInstrumenter({ compact: false, preserveComments: true });
		const code = instrumenter.instrumentSync(await readFile(join(root, name), "utf8"), name);
		// Every script starts at zero, including ones no test ever loads.
		browser.addFileCoverage(instrumenter.lastFileCoverage());
		await writeFile(join(workDir, name), code);
	}

	const unit = start(["cargo", "test", "--locked", "--lib"], { env: cargoEnv, stdout: "pipe" });
	const suite = start([
		// Instrumented code is slower, so a busy machine needs more than Bun's 5 seconds a test.
		process.execPath, "test", "--no-env-file", "--parallel", "--only-failures", "--timeout=30000", "--preload", "./preload.cjs",
		"--reporter=junit", `--reporter-outfile=${join(reportDir, "tests.xml")}`,
	], {
		cwd: workDir,
		// Do not inherit production credentials, services, or the data directory.
		env: {
			PATH: process.env.PATH, TZ: "UTC", REDDONT_DATA_DIR: join(workDir, "data"), BROWSER_COVERAGE_DIR: rawDir,
			REDDONT_TEST_TARGET: join(cargoEnv.CARGO_TARGET_DIR, "debug"), LLVM_PROFILE_FILE: cargoEnv.LLVM_PROFILE_FILE,
		},
	});
	const [unitOutput, ...exits] = await Promise.all([new Response(unit.stdout).text(), unit.exited, suite.exited]);
	if (exits[0] !== 0) console.error(unitOutput);
	assert.deepEqual(exits, [0, 0], "Tests failed; the coverage badge was not updated");
	const [, unitPassed, unitIgnored] = unitOutput.match(/test result: ok\. (\d+) passed; 0 failed; (\d+) ignored/) ?? [];
	const junit = await readFile(join(reportDir, "tests.xml"), "utf8");
	const suitePassed = Number(junit.match(/<testsuites\b[^>]*\btests="(\d+)"/)?.[1]);
	assert(Number(unitPassed) > 0 && suitePassed > 0, "No completed tests were reported");
	assert(unitIgnored === "0" && !/\b(?:skipped|failures|errors)="[1-9]\d*"/.test(junit), "Tests were skipped; do not publish partial coverage");

	const lcovFile = join(rawDir, "rust.info");
	await run("Reporting", ["cargo", "llvm-cov", "report", "--lcov", "--output-path", lcovFile], { env: cargoEnv, stderr: "ignore" });
	const lines = await rustLines(await readFile(lcovFile, "utf8"));
	const snapshots = (await readdir(rawDir)).filter((name) => name.endsWith(".json"));
	for (const snapshot of snapshots) browser.merge(JSON.parse(await readFile(join(rawDir, snapshot), "utf8")));
	assert.deepEqual(browser.files().sort(), scripts, "The browser scripts measured aren't the ones in src/public");
	for (const name of scripts) lines[name] = browser.fileCoverageFor(name).getLineCoverage();

	// Every source file is in the total, unless it has nothing to run.
	const sourceHash = createHash("sha256");
	const files = [...(await sourceFiles("src", ".rs")), ...scripts];
	for (const name of files) {
		const source = await readFile(join(root, name), "utf8");
		sourceHash.update(name).update("\0").update(source).update("\0");
		assert(name in lines || !/\bfn \w/.test(source), `${name} was not measured`);
	}
	// Reached only by the servers the tests start, which are separate processes.
	assert(Object.values(lines["src/main.rs"]).some((count) => count > 0), "The servers' coverage was not collected");

	const measured = files.filter((name) => name in lines);
	const byFile = Object.fromEntries(measured.map((name) => {
		const counts = Object.values(lines[name]);
		return [name, { covered: counts.filter((count) => count > 0).length, total: counts.length }];
	}));
	const sum = (counted, field) => counted.reduce((total, name) => total + byFile[name][field], 0);
	const totals = (counted) => ({ covered: sum(counted, "covered"), total: sum(counted, "total") });
	const { covered, total } = totals(measured);
	const percent = Number((100 * covered / total).toFixed(2));
	const summary = {
		metric: "Line coverage",
		covered, total, percent,
		rust: totals(measured.filter((name) => name.endsWith(".rs"))),
		browser: totals(scripts),
		tests: { passed: Number(unitPassed) + suitePassed, skipped: 0, failed: 0 },
		sourceSha256: sourceHash.digest("hex"),
		files: byFile,
	};
	await writeFile(join(reportDir, "summary.json"), `${JSON.stringify(summary, null, 2)}\n`);
	await writeFile(join(reportDir, "lcov.info"), measured.map((name) => [
		`SF:${name}`, ...Object.entries(lines[name]).map(([line, count]) => `DA:${line},${count}`),
		`LH:${byFile[name].covered}`, `LF:${byFile[name].total}`, "end_of_record\n",
	].join("\n")).join(""));

	console.log(`\nLine coverage: ${covered} / ${total} × 100 = ${percent.toFixed(2)}% (${measured.length} files, ${summary.tests.passed} tests)`);
	for (const [what, part] of [["Rust", summary.rust], ["Browser scripts", summary.browser]]) console.log(`  ${what}: ${part.covered} / ${part.total}`);
	console.log(`Reports: ${relative(root, reportDir)}/`);
	// Compare the counts: a rounded percentage can say 100.00 with a line missed.
	const uncovered = measured.flatMap((name) => {
		const missed = Object.entries(lines[name]).filter(([, count]) => count === 0).map(([line]) => line);
		return missed.length ? [`  ${name}: ${missed.join(", ")}`] : [];
	});
	assert(covered === total, `100% line coverage is required. Not covered:\n${uncovered.join("\n")}`);
	if (updateBadge) {
		for (const name of ["readme.md", "docs/development/coverage.md"]) {
			const path = join(root, name);
			const markdown = await readFile(path, "utf8");
			// Replace only the number and colour, so the badge's style query survives.
			const pattern = /https:\/\/img\.shields\.io\/badge\/coverage-[^?)\s]+/;
			assert(pattern.test(markdown), `Coverage badge not found in ${name}`);
			await writeFile(path, markdown.replace(pattern, badgeUrl(percent)));
		}
		await writeFile(join(root, "docs/assets/coverage-summary.json"), `${JSON.stringify(summary, null, 2)}\n`);
		console.log("Updated the README badge and published coverage summary.");
	}
} finally {
	await rm(workDir, { recursive: true, force: true });
}
