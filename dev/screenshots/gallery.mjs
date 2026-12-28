import assert from "node:assert/strict";
import { cp, mkdir, readFile } from "node:fs/promises";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";
import { ROOT, startApp } from "./app.mjs";
import { MEDIA, NOW, posts, respond, users } from "./fixtures/content.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const OUTPUT = join(ROOT, "docs/assets/screenshots");
const mediaNames = new Set(["lake.svg", "observatory.svg", "desk.svg", "sunrise.svg", "community.svg"]);
const errors = [];
const shots = [];
let browser;
let app;

async function cleanup() {
	try {
		await browser?.close();
	} finally {
		await app?.stop();
	}
}

for (const [signal, code] of [["SIGINT", 130], ["SIGTERM", 143]]) {
	process.once(signal, () => { cleanup().finally(() => process.exit(code)); });
}

async function newPage(theme, phone = false) {
	const context = await browser.newContext({
		viewport: phone ? { width: 390, height: 844 } : { width: 1280, height: 900 },
		deviceScaleFactor: phone ? 2 : 1,
		isMobile: phone, hasTouch: phone,
		colorScheme: theme === "light" ? "light" : "dark",
		locale: "en-US", timezoneId: "UTC", reducedMotion: "reduce",
		serviceWorkers: "block",
	});
	await context.addCookies([app.session(`weekend_reader_${theme}`)]);
	// Only this instance and checked-in illustrations may load. New external requests fail the run.
	await context.route("**/*", async (route) => {
		const url = new URL(route.request().url());
		if (url.origin === app.base) return route.continue();
		let name;
		if (url.origin === MEDIA && mediaNames.has(basename(url.pathname))) name = basename(url.pathname);
		if (url.origin === "https://www.redditstatic.com" && url.pathname.startsWith("/avatars/defaults/v2/avatar_default_")) name = "community.svg";
		if (name) return route.fulfill({ contentType: "image/svg+xml", body: await readFile(join(HERE, "fixtures", name)) });
		errors.push(`Unexpected browser request: ${url.origin}${url.pathname}`);
		return route.abort();
	});
	const page = await context.newPage();
	await page.clock.setFixedTime(NOW);
	page.on("pageerror", (error) => errors.push(error.message));
	page.on("response", (response) => {
		if (response.status() >= 400) errors.push(`HTTP ${response.status()}: ${response.url()}`);
	});
	return page;
}

async function open(page, path, ready) {
	const response = await page.goto(app.base + path, { waitUntil: "networkidle" });
	assert(response.ok(), `${path}: HTTP ${response.status()}`);
	await page.locator(ready).first().waitFor();
}

async function shoot(page, name) {
	await page.evaluate(() => document.fonts.ready);
	await page.waitForFunction(() => [...document.images].every((image) => {
		const box = image.getBoundingClientRect();
		const visible = image.checkVisibility() && box.width > 0 && box.height > 0 && box.top < innerHeight && box.bottom > 0;
		return !visible || (image.complete && image.naturalWidth > 0);
	}));
	await page.mouse.move(page.viewportSize().width - 1, 0);
	await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
	assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${name}: horizontal overflow`);
	const path = join(app.folder, "images", `${name}.png`);
	await page.screenshot({ path, animations: "disabled", caret: "hide" });
	shots.push(name);
	console.log(`Captured ${name}`);
}

async function main() {
	app = await startApp({ users, respond, now: NOW });
	await mkdir(join(app.folder, "images"));
	console.log("Capturing the real app with fictional content...");
	browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || undefined });

	const desktop = await newPage("res");
	await open(desktop, "/?view=compact", "article.post");
	assert.equal(await desktop.locator("article.post").count(), posts.length);
	await shoot(desktop, "desktop-home");
	await desktop.locator('.expando-button[aria-controls="lake"]').click();
	await desktop.locator("#lake[open]").waitFor();
	await shoot(desktop, "readme-home");
	await open(desktop, "/r/TrailNotes?view=compact", ".titlebox");
	await desktop.locator('.expando-button[aria-controls="lake"]').click();
	await shoot(desktop, "desktop-community");
	await open(desktop, "/comments/weekend?view=compact", ".comment-info-container");
	await shoot(desktop, "desktop-comments");
	await open(desktop, "/subs", "#subs-list .sub-title");
	await shoot(desktop, "desktop-subscriptions");
	await open(desktop, "/dashboard", "#pref-theme");
	await shoot(desktop, "desktop-preferences");
	await desktop.context().close();

	const light = await newPage("light");
	await open(light, "/?view=compact", "article.post");
	await light.locator('.expando-button[aria-controls="lake"]').click();
	await shoot(light, "desktop-light");
	await light.context().close();

	const phone = await newPage("dark", true);
	await open(phone, "/?view=card", "article.post");
	await shoot(phone, "phone-home");
	await open(phone, "/r/TrailNotes?view=card", ".m-community-name");
	await shoot(phone, "phone-community");
	await phone.locator("details.m-drawer > summary").click();
	await phone.locator("details.m-drawer[open] .m-drawer-sub").first().waitFor();
	await shoot(phone, "phone-navigation");
	await open(phone, "/comments/weekend?view=card", ".m-comment-head");
	await shoot(phone, "phone-comments");
	await open(phone, "/subs", "#subs-list .sub-title");
	await shoot(phone, "phone-subscriptions");
	await phone.context().close();

	assert.deepEqual(app.unexpected, [], "Requests without a fixture");
	assert.deepEqual(errors, [], "Browser errors or unexpected requests");
	// Publish only after every capture and assertion succeeds; failed runs leave old images intact.
	await mkdir(OUTPUT, { recursive: true });
	for (const name of shots) await cp(join(app.folder, "images", `${name}.png`), join(OUTPUT, `${name}.png`));
	console.log(`Saved ${shots.length} screenshots to docs/assets/screenshots/`);
}

try {
	await main();
} catch (error) {
	console.error(error);
	if (app?.unexpected.length) console.error("Requests without a fixture:", app.unexpected);
	process.exitCode = 1;
} finally {
	await cleanup();
}
