const { describe, expect, test } = require("bun:test");
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const net = require("node:net");
const os = require("node:os");
const path = require("node:path");
const { selfSignedCertificate } = require("./test-support/certificate.cjs");
const { responseCookies } = require("./test-support/server.cjs");
const toolEnv = require("./test-support/tool-env.cjs");

// Starts the app directly with a temporary data directory and only the given
// settings, collecting its log output.
function startApp(dataDir, env) {
	const app = spawn(process.execPath, ["run", "--no-env-file", path.join(__dirname, "index.js")], {
		env: {
			...toolEnv,
			REDDONT_DATA_DIR: dataDir,
			REDDONT_PORT: "0",
			HTTP_BINDING: "127.0.0.1",
			...env,
		},
		stdio: ["ignore", "pipe", "pipe"],
	});
	app.log = "";
	app.stdout.on("data", (chunk) => { app.log += chunk; });
	app.stderr.on("data", (chunk) => { app.log += chunk; });
	app.exited = new Promise((resolve) => app.once("exit", resolve));
	return app;
}

// The HTTPS startup message names the configured port, so the test picks one.
async function freePort() {
	const probe = net.createServer();
	await new Promise((resolve) => probe.listen(0, "127.0.0.1", resolve));
	const { port } = probe.address();
	await new Promise((resolve) => probe.close(resolve));
	return port;
}

async function waitForLog(app, text) {
	for (let i = 0; i < 200 && !app.log.includes(text); i++) {
		if (app.exitCode !== null) break;
		await new Promise((resolve) => setTimeout(resolve, 50));
	}
	expect(app.log).toContain(text);
}

describe("server startup", () => {
	test("sends browser security headers on pages, static files and errors", async () => {
		const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-startup-"));
		const app = startApp(dataDir, {});
		try {
			await waitForLog(app, "HTTP server started");
			// No JWT_SECRET_KEY here: the log says sessions end on restart.
			expect(app.log).toContain("[WARN] JWT_SECRET_KEY is unset");
			const base = `http://127.0.0.1:${app.log.match(/HTTP server started on port (\d+)/)[1]}`;
			for (const route of ["/login", "/styles.css", "/vendor/dash.all.min.js", "/api/v1/health", "/missing-page"]) {
				const response = await fetch(base + route, { redirect: "manual" });
				expect(response.headers.get("x-content-type-options"), route).toBe("nosniff");
				expect(response.headers.get("x-frame-options"), route).toBe("DENY");
				expect(response.headers.get("referrer-policy"), route).toBe("same-origin");
				expect(response.headers.has("x-powered-by"), route).toBe(false);
			}

			// Text goes out compressed, and a file under its current version's
			// address is kept for good; under any other it's checked each time.
			const page = await fetch(`${base}/login`);
			expect(page.headers.get("content-encoding")).toBeTruthy();
			const html = await page.text();
			for (const file of ["/styles.css", "/mobile.css", "/desktop.css", "/comments.js", "/vendor/dash.all.min.js"]) {
				const versioned = html.match(new RegExp(`"(${file.replaceAll(".", "\\.")}\\?v=[0-9a-f]{12})"`))?.[1];
				expect(versioned, file).toBeTruthy();
				const kept = await fetch(base + versioned);
				expect(kept.headers.get("cache-control"), file).toBe("public, max-age=31536000, immutable");
				expect(kept.headers.get("content-encoding"), file).toBeTruthy();
				for (const other of [file, `${file}?v=000000000000`]) {
					expect((await fetch(base + other)).headers.get("cache-control"), other).toBe("public, max-age=0");
				}
			}
			expect((await fetch(`${base}/icons/icon-192.png`)).headers.has("content-encoding")).toBe(false);
			// dash.js waits for a video to need it.
			expect(html).not.toContain('<script src="/vendor');
		} finally {
			app.kill();
			await app.exited;
			fs.rmSync(dataDir, { recursive: true, force: true });
		}
	}, 15000);

	test("warns, without asking Reddit, when USE_REDDIT_OAUTH has no usable REDDIT_APP_ID", async () => {
		const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-startup-"));
		const app = startApp(dataDir, { USE_REDDIT_OAUTH: "true", REDDIT_APP_ID: "not an app id" });
		try {
			await waitForLog(app, "HTTP server started");
			expect(app.log).toContain("USE_REDDIT_OAUTH is on, but REDDIT_APP_ID isn't an installed app's ID");
			expect(app.log).not.toContain("is on for every user");
		} finally {
			app.kill();
			await app.exited;
			fs.rmSync(dataDir, { recursive: true, force: true });
		}
	});

	test("trusts the certificate authorities in NODE_EXTRA_CA_CERTS, and starts without ones it can't read", async () => {
		const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-startup-"));
		const { cert, key } = selfSignedCertificate();
		const file = (name, text) => {
			fs.writeFileSync(path.join(dataDir, name), text);
			return path.join(dataDir, name);
		};
		// The sign-on provider's discovery document, over a private authority's TLS.
		const issuer = "https://idp.test";
		const provider = Bun.serve({
			port: 0,
			hostname: "127.0.0.1",
			tls: { cert, key },
			fetch: () =>
				Response.json({
					issuer,
					authorization_endpoint: `${issuer}/authorize`,
					token_endpoint: `${issuer}/token`,
					jwks_uri: `${issuer}/jwks`,
				}),
		});
		const unusable = "The certificates in NODE_EXTRA_CA_CERTS can't be used:";
		const mangled = cert.replace(/\n[^-]+\n/, "\nAAAA\n");
		try {
			for (const [certificates, signOn, warning] of [
				[file("private-ca.pem", cert), "[INFO] OIDC enabled", null],
				[undefined, "[INFO] OIDC not enabled", null],
				[file("empty.pem", ""), "[INFO] OIDC not enabled", `${unusable} The file has none in PEM format`],
				[file("mangled.pem", mangled), "[INFO] OIDC not enabled", unusable],
				[path.join(dataDir, "missing.pem"), "[INFO] OIDC not enabled", `${unusable} I/O error: No such file`],
			]) {
				const app = startApp(dataDir, {
					...(certificates && { NODE_EXTRA_CA_CERTS: certificates }),
					REDDONT_TEST_UPSTREAM: provider.url.href,
					OIDC_ENABLED: "true",
					OIDC_ISSUER_URL: issuer,
					OIDC_CLIENT_ID: "reddont",
					OIDC_CLIENT_SECRET: "client-secret",
					OIDC_REDIRECT_URI: "https://reddont.test/auth/oidc/callback",
				});
				try {
					await waitForLog(app, "HTTP server started");
					expect(app.log).toContain(signOn);
					if (warning) expect(app.log).toContain(`[WARN] ${warning}`);
					else expect(app.log).not.toContain("NODE_EXTRA_CA_CERTS");
				} finally {
					app.kill();
					await app.exited;
				}
			}
		} finally {
			provider.stop(true);
			fs.rmSync(dataDir, { recursive: true, force: true });
		}
	}, 30000);

	test("starts without single sign-on when the provider cannot be reached", async () => {
		const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-startup-"));
		const app = startApp(dataDir, {
			OIDC_ENABLED: "true",
			OIDC_ISSUER_URL: `https://127.0.0.1:${await freePort()}`,
			OIDC_CLIENT_ID: "reddont",
			OIDC_CLIENT_SECRET: "client-secret",
			OIDC_REDIRECT_URI: "https://reddont.test/auth/oidc/callback",
		});
		try {
			await waitForLog(app, "HTTP server started");
			expect(app.log).toContain("[ERROR] OIDC initialization failed. Falling back to other auth methods.");
			expect(app.log).toContain("[INFO] OIDC not enabled");
			expect(app.log).not.toContain("client-secret");
			const base = `http://127.0.0.1:${app.log.match(/HTTP server started on port (\d+)/)[1]}`;
			const login = await fetch(`${base}/login`, { redirect: "manual" });
			expect(login.status).toBe(200);
			expect(await login.text()).toContain('name="password"');
		} finally {
			app.kill();
			await app.exited;
			fs.rmSync(dataDir, { recursive: true, force: true });
		}
	}, 15000);

	test("stops instead of serving plain HTTP when the TLS files cannot be read", async () => {
		const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-startup-"));
		try {
			const app = startApp(dataDir, {
				REDDONT_SSL_CERT_PATH: path.join(dataDir, "missing-cert.pem"),
				REDDONT_SSL_KEY_PATH: path.join(dataDir, "missing-key.pem"),
			});
			expect(await app.exited).toBe(1);
			expect(app.log).toContain("Failed to load SSL certificate or key");
			expect(app.log).not.toContain("server started");
		} finally {
			fs.rmSync(dataDir, { recursive: true, force: true });
		}
	}, 15000);

	test("stops, saying why but not the key, when JWT_SECRET_KEY is too short to keep", async () => {
		const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-startup-"));
		try {
			const app = startApp(dataDir, { JWT_SECRET_KEY: "hunter2-short-key" });
			expect(await app.exited).toBe(1);
			expect(app.log).toContain("[ERROR] JWT_SECRET_KEY is shorter than 32 characters, so reddont did not start.");
			expect(app.log).toContain("openssl rand -hex 32");
			expect(app.log).not.toContain("hunter2");
			expect(app.log).not.toContain("server started");
			// It stops before opening the database.
			expect(fs.existsSync(path.join(dataDir, "reddont.db"))).toBe(false);
		} finally {
			fs.rmSync(dataDir, { recursive: true, force: true });
		}
	}, 15000);

	test("stops, saying why but not the key, when JWT_SECRET_KEY can't sign sessions", async () => {
		const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-startup-"));
		try {
			const { cert, key } = selfSignedCertificate();
			for (const JWT_SECRET_KEY of [key, cert]) {
				const app = startApp(dataDir, { JWT_SECRET_KEY });
				expect(await app.exited).toBe(1);
				expect(app.log).toContain("[ERROR] JWT_SECRET_KEY is a private key, public key or certificate");
				expect(app.log).toContain("openssl rand -hex 32");
				expect(app.log).not.toContain(JWT_SECRET_KEY.split("\n")[1]);
				expect(app.log).not.toContain("server started");
				// It stops before opening the database.
				expect(fs.existsSync(path.join(dataDir, "reddont.db"))).toBe(false);
			}
		} finally {
			fs.rmSync(dataDir, { recursive: true, force: true });
		}
	}, 15000);

	test("stops, saying why, when the media cache folder cannot be created", async () => {
		const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-startup-"));
		try {
			const file = path.join(dataDir, "a-file");
			fs.writeFileSync(file, "");
			const app = startApp(dataDir, { MEDIA_PROXY: "disk", MEDIA_CACHE_DIR: path.join(file, "media") });
			expect(await app.exited).toBe(1);
			expect(app.log).toContain("Server startup failed");
			expect(app.log).toContain(file);
			expect(app.log).not.toContain("server started");
		} finally {
			fs.rmSync(dataDir, { recursive: true, force: true });
		}
	}, 15000);

	test("stops, saying why, when REDDONT_PORT isn't a port", async () => {
		const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-startup-"));
		try {
			const app = startApp(dataDir, { REDDONT_PORT: "http" });
			expect(await app.exited).toBe(1);
			expect(app.log).toContain('[ERROR] Server startup failed REDDONT_PORT should be a port number, not "http"');
		} finally {
			fs.rmSync(dataDir, { recursive: true, force: true });
		}
	}, 15000);

	test("says how the media proxy keeps files, and which of its settings it can't use", async () => {
		for (const [env, line] of [
			[{ MEDIA_PROXY: "disk", MEDIA_CACHE_HOURS: "0" }, "[INFO] Media proxy: disk, keeping Reddit's media in "],
			[{ MEDIA_PROXY: "disk", MEDIA_CACHE_HOURS: "0" }, "/media-cache until deleted"],
			[{ MEDIA_PROXY: "sometimes" }, '[WARN] MEDIA_PROXY must be stream or disk, not "sometimes"'],
		]) {
			const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-startup-"));
			const app = startApp(dataDir, env);
			try {
				await waitForLog(app, "HTTP server started");
				expect(app.log).toContain(line);
			} finally {
				app.kill();
				await app.exited;
				fs.rmSync(dataDir, { recursive: true, force: true });
			}
		}
	}, 15000);

	test("starts with an unusable REVERSE_PROXY_WHITELIST and trusts no forwarded headers", async () => {
		const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-startup-"));
		const app = startApp(dataDir, {
			REVERSE_PROXY_WHITELIST: "reverse-proxy",
			REDDONT_DISABLE_SSL: "true",
			JWT_SECRET_KEY: "isolated-startup-test-session-secret",
		});
		try {
			await waitForLog(app, "HTTP server started");
			expect(app.log).toContain("REVERSE_PROXY_WHITELIST should list IP addresses or CIDR ranges");
			expect(app.log).not.toContain("JWT_SECRET_KEY is unset");
			const base = `http://127.0.0.1:${app.log.match(/HTTP server started on port (\d+)/)[1]}`;
			const page = await fetch(`${base}/login`);
			const csrf = page.headers.getSetCookie()[0].split(";")[0];
			const response = await fetch(`${base}/login`, {
				method: "POST",
				headers: { Cookie: csrf, "X-Forwarded-For": "198.51.100.7" },
				body: new URLSearchParams({ _csrf: csrf.split("=")[1], username: "nobody", password: "wrong" }),
			});
			expect(response.status).toBe(200);
			await waitForLog(app, 'Failed sign-in for user "nobody" from 127.0.0.1');
		} finally {
			app.kill();
			await app.exited;
			fs.rmSync(dataDir, { recursive: true, force: true });
		}
	}, 15000);

	test("serves HTTPS with the configured certificate and secure cookies", async () => {
		const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "reddont-startup-"));
		const { cert, key } = selfSignedCertificate();
		fs.writeFileSync(path.join(dataDir, "cert.pem"), cert);
		fs.writeFileSync(path.join(dataDir, "key.pem"), key);
		const port = await freePort();
		const app = startApp(dataDir, {
			REDDONT_PORT: String(port),
			REDDONT_SSL_CERT_PATH: path.join(dataDir, "cert.pem"),
			REDDONT_SSL_KEY_PATH: path.join(dataDir, "key.pem"),
		});
		try {
			await waitForLog(app, `HTTPS server started on port ${port}`);
			const response = await fetch(`https://127.0.0.1:${port}/login`, { tls: { ca: cert } });

			expect(response.status).toBe(200);
			expect(await response.text()).toContain('name="password"');
			// Secure cookies take the __Host- prefix, which a browser accepts
			// only from this host, over HTTPS, for the whole site.
			const cookies = responseCookies(response);
			expect(cookies.csrf_token).toBeUndefined();
			expect(cookies["__Host-csrf_token"].attributes).toEqual(expect.arrayContaining(["secure", "path=/"]));
			expect(cookies["__Host-csrf_token"].attributes.some((attribute) => attribute.startsWith("domain="))).toBe(false);
		} finally {
			app.kill();
			await app.exited;
			fs.rmSync(dataDir, { recursive: true, force: true });
		}
	}, 15000);
});
