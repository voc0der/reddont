import assert from 'node:assert/strict';
import { chromium } from 'playwright';
import { startApp } from './app.mjs';
import { respond, users } from './fixtures/comments.mjs';

const app = await startApp({ users, respond });
const { base } = app;
let browser;
try {
  browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || undefined });
  for (const phone of [false, true]) {
    for (const theme of ['res', 'light', 'dark']) {
      const context = await browser.newContext({ viewport: phone ? { width: 390, height: 844 } : { width: 1280, height: 900 }, isMobile: phone, hasTouch: phone, colorScheme: theme === 'light' ? 'light' : 'dark', serviceWorkers: 'block' });
      await context.addCookies([app.session(`reader_${theme}`)]);
      await context.route('**/*', (route) => new URL(route.request().url()).origin === base ? route.continue() : route.abort());
      const page = await context.newPage();
      const errors = [];
      page.on('pageerror', (error) => errors.push(error.message));
      await page.goto(`${base}/comments/post1?sort=new`);
      await page.locator('form.more').first().waitFor();
      await page.waitForTimeout(250);
      assert.equal(await page.locator('#c0').count(), 0, 'Disabled preference must not load automatically');
      const original = page.url();
      let active = 0, maximum = 0, requests = 0;
      await page.route('**/comments/post1/more', async (route) => {
        active++; maximum = Math.max(maximum, active); requests++;
        await new Promise((resolve) => setTimeout(resolve, 100));
        const response = await route.fetch();
        await route.fulfill({ response });
        active--;
      });
      // Rapid clicks on two different groups must serialize, and duplicate clicks must not request twice.
      await page.evaluate(() => {
        const buttons = [...document.querySelectorAll('form.more button')];
        buttons[1].click(); buttons[1].click(); buttons[0].click();
      });
      await page.locator('#reply2').waitFor();
      await page.locator('#c99').waitFor();
      assert.equal(maximum, 1);
      assert.equal(requests, 2);
      assert.equal(page.url(), original);
      assert.equal(await page.locator('.comments-container > .comment').count(), 101);
      assert.equal(await page.locator('#existing > .comment-content > .replies > .comment').count(), 2);
      assert.equal(await page.locator('#c0 #child #grandchild').count(), 1);
      assert.equal(await page.locator('.comments-container > form.more input[name=children]').inputValue(), Array.from({ length: 105 }, (_, i) => `c${i + 100}`).join(','));
      assert.equal(await page.locator('#c0').evaluate((e) => e.closest('.comment').classList.contains('first')), true);
      assert.equal(await page.locator('#reply1').evaluate((e) => e.closest('.comment').classList.contains('alt')), true);
      assert.equal(await page.locator('.comments-container > form.more button').evaluate((e) => getComputedStyle(e).backgroundColor), 'rgba(0, 0, 0, 0)');
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
      // A transient failure must leave the group intact and enabled for retry.
      await page.unroute('**/comments/post1/more');
      await page.route('**/comments/post1/more', (route) => route.fulfill({ status: 502, body: 'Temporary failure' }), { times: 1 });
      await page.locator('.comments-container > form.more button').click();
      await page.getByRole('status').filter({ hasText: 'Could not load comments' }).waitFor();
      assert.equal(await page.locator('.comments-container > form.more button').isEnabled(), true);
      await page.locator('.comments-container > form.more button').click();
      await page.locator('#c199').waitFor();
      await page.locator('.comments-container > form.more button').click();
      await page.locator('#c204').waitFor();
      assert.equal(await page.locator('.comments-container > form.more').count(), 0);
      assert.equal(await page.locator('.comments-container > .comment').count(), 206);
      const ids = await page.locator('.comment > details[id]').evaluateAll((nodes) => nodes.map((node) => node.id));
      assert.equal(new Set(ids).size, ids.length);
      assert.equal(page.url(), original);
      assert.deepEqual(errors, []);
      console.log(`PASS ${phone ? 'phone' : 'desktop'} ${theme}: 205 siblings, nested replies, serialized loads, retry, no duplicate IDs`);
      await context.close();

      const autoContext = await browser.newContext({ viewport: phone ? { width: 390, height: 844 } : { width: 1280, height: 900 }, isMobile: phone, hasTouch: phone, colorScheme: theme === 'light' ? 'light' : 'dark', serviceWorkers: 'block' });
      await autoContext.addCookies([app.session(`reader_auto_${theme}`)]);
      await autoContext.route('**/*', (route) => new URL(route.request().url()).origin === base ? route.continue() : route.abort());
      const autoPage = await autoContext.newPage();
      const autoErrors = [];
      autoPage.on('pageerror', (error) => autoErrors.push(error.message));
      let automaticRequests = 0;
      autoPage.on('request', (request) => { if (request.url().endsWith('/comments/post1/more')) automaticRequests++; });
      await autoPage.goto(`${base}/comments/post1?sort=new`);
      await autoPage.locator('#c99').waitFor();
      await autoPage.waitForTimeout(250);
      assert.equal(automaticRequests, 1, 'Load one batch while the bottom is visible');
      assert.equal(await autoPage.locator('#reply1').count(), 0, 'Nested replies must remain manual');
      await autoPage.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
      await autoPage.locator('#c199').waitFor();
      await autoPage.waitForTimeout(250);
      assert.equal(automaticRequests, 2);
      await autoPage.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
      await autoPage.locator('#c204').waitFor();
      assert.equal(automaticRequests, 3);
      assert.equal(await autoPage.locator('.comments-container > form.more').count(), 0);
      assert.equal(await autoPage.locator('.comments-container > .comment').count(), 206);
      assert.equal(await autoPage.locator('#existing form.more').count(), 1);
      const autoIds = await autoPage.locator('.comment > details[id]').evaluateAll((nodes) => nodes.map((node) => node.id));
      assert.equal(new Set(autoIds).size, autoIds.length);
      assert.equal(autoPage.url(), `${base}/comments/post1?sort=new`);
      assert.deepEqual(autoErrors, []);
      console.log(`PASS ${phone ? 'phone' : 'desktop'} ${theme}: preference enabled, three automatic batches, nested groups stay manual`);
      await autoContext.close();
    }
  }
  const context = await browser.newContext({ javaScriptEnabled: false, serviceWorkers: 'block' });
  await context.addCookies([app.session('reader_res')]);
  await context.route('**/*', (route) => new URL(route.request().url()).origin === base ? route.continue() : route.abort());
  const page = await context.newPage();
  await page.goto(`${base}/comments/post1`);
  await page.locator('.comments-container > form.more button').click();
  await page.locator('#c99').waitFor();
  await page.locator('.comments-container > form.more button').click();
  await page.locator('#c199').waitFor();
  assert.equal(await page.locator('.comments-container > form.more input[name=children]').inputValue(), 'c200,c201,c202,c203,c204');
  console.log('PASS JavaScript disabled: form navigation and subsequent batch');
  await context.close();

  const retryContext = await browser.newContext({ serviceWorkers: 'block' });
  await retryContext.addCookies([app.session('reader_auto_res')]);
  await retryContext.route('**/*', (route) => new URL(route.request().url()).origin === base ? route.continue() : route.abort());
  const retryPage = await retryContext.newPage();
  let attempts = 0;
  await retryPage.route('**/comments/post1/more', (route) => {
    attempts++;
    return attempts === 1 ? route.fulfill({ status: 502, body: 'Temporary failure' }) : route.continue();
  });
  await retryPage.goto(`${base}/comments/post1`);
  await retryPage.getByRole('status').filter({ hasText: 'Could not load comments' }).waitFor();
  await retryPage.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
  await retryPage.waitForTimeout(500);
  assert.equal(attempts, 1, 'A failed automatic load must not retry itself');
  await retryPage.locator('.comments-container > form.more button').click();
  await retryPage.locator('#c99').waitFor();
  await retryPage.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
  await retryPage.locator('#c199').waitFor();
  assert.equal(attempts, 3, 'Manual retry must restore automatic loading for subsequent batches');
  console.log('PASS automatic error: no retry loop, manual recovery resumes infinite scrolling');
  await retryContext.close();
  assert.deepEqual(app.unexpected, [], 'Requests without a fixture');
} finally {
  await browser?.close();
  await app.stop();
}
