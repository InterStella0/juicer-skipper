import { readFileSync } from 'node:fs';
import { type BrowserContext, chromium, expect, type Page, test } from '@playwright/test';

const ID = 'xeEUPV25hcI';
const build = new URL('../.output/chrome-mv3', import.meta.url).pathname;
const watchPage = readFileSync(new URL('./watch.html', import.meta.url), 'utf8');

const ready = {
  videoId: ID,
  status: 'ready',
  durationMs: 120_000,
  segments: [
    { id: 1, startMs: 10_000, endMs: 30_000, kind: 'paused_talk', action: 'skip' },
    { id: 2, startMs: 50_000, endMs: 60_000, kind: 'paused_talk', action: 'button' },
    { id: 3, startMs: 80_000, endMs: 90_000, kind: 'talk_over', action: 'marker' },
  ],
};

let context: BrowserContext;
let calls: { path: string; body: any }[];
let answer: object;

test.beforeEach(async () => {
  calls = [];
  answer = ready;
  context = await chromium.launchPersistentContext('', {
    channel: 'chromium',
    args: [`--disable-extensions-except=${build}`, `--load-extension=${build}`, '--autoplay-policy=no-user-gesture-required'],
  });
  await context.route('https://www.youtube.com/**', (route) =>
    route.fulfill({ contentType: 'text/html', body: watchPage }));
  await context.route('http://localhost:8090/**', (route) => {
    const path = new URL(route.request().url()).pathname;
    calls.push({ path, body: route.request().postDataJSON() });
    if (path === '/v1/channels') return route.fulfill({ json: [{ id: 'UC1', handle: '@xqcow', name: 'xQc' }] });
    if (path.endsWith('/segments')) return route.fulfill({ json: answer });
    return route.fulfill({ status: 202 });
  });
});
test.afterEach(() => context.close());

const welcome = async () => {
  const find = () => context.pages().find((p) => p.url().endsWith('/welcome.html'));
  await expect.poll(find).toBeTruthy();
  return find()!;
};
const open = async (query = '') => {
  const page = await context.newPage();
  await page.goto(`https://www.youtube.com/watch?v=${ID}${query}`);
  return page;
};
const playFrom = (page: Page, time: number) =>
  page.evaluate((t) => {
    const v = document.querySelector('video')!;
    v.currentTime = t;
    return v.play();
  }, time);
const time = (page: Page) => page.evaluate(() => document.querySelector('video')!.currentTime);
const panel = (page: Page) => page.locator('.juicer-skipper-panel');

test('skips a pause, and Undo goes back for good', async () => {
  const page = await open();
  await expect(page.locator('.juicer-skipper-mark')).toHaveCount(3);
  await playFrom(page, 9);
  await expect(panel(page)).toContainText('Skipped 20s');
  expect(await time(page)).toBeGreaterThan(29.8);
  await panel(page).getByRole('button', { name: 'Undo' }).click();
  await page.waitForTimeout(1000);
  expect(await time(page)).toBeLessThan(13);
});

test('places markers along the whole bar, not one chapter', async () => {
  const page = await open();
  await expect(page.locator('.juicer-skipper-mark')).toHaveCount(3);
  const bar = (await page.locator('.ytp-progress-bar').boundingBox())!;
  const last = (await page.locator('.juicer-skipper-mark').last().boundingBox())!;
  expect((last.x - bar.x) / bar.width).toBeCloseTo(80 / 120, 2);
});

test('offers a button when unsure, and leaves talk-over alone', async () => {
  const page = await open();
  await expect(page.locator('.juicer-skipper-mark')).toHaveCount(3);
  await playFrom(page, 49);
  await expect(panel(page)).toContainText('Paused to talk?');
  expect(await time(page)).toBeLessThan(55);
  await panel(page).getByRole('button', { name: 'Skip' }).click();
  await expect.poll(() => time(page)).toBeGreaterThan(59.8);
  await playFrom(page, 79);
  await page.waitForTimeout(2000);
  expect(await time(page)).toBeLessThan(85);
});

test('asks at every pause when set to ask', async () => {
  const id = (await welcome()).url().split('/')[2];
  const page = await open();
  await expect(page.locator('.juicer-skipper-mark')).toHaveCount(3);
  const popup = await context.newPage();
  await popup.goto(`chrome-extension://${id}/popup.html`);
  await expect(popup.getByRole('radio', { name: 'Auto' })).toBeChecked();
  await popup.getByRole('radio', { name: 'Ask me' }).check();
  await popup.reload();
  await expect(popup.getByRole('radio', { name: 'Ask me' })).toBeChecked();
  await page.bringToFront();
  await playFrom(page, 9);
  await expect(panel(page)).toContainText('Paused to talk?');
  expect(await time(page)).toBeLessThan(15);
  await panel(page).getByRole('button', { name: 'Skip' }).click();
  await expect(panel(page)).toContainText('Skipped');
  expect(await time(page)).toBeGreaterThan(29.8);
});

test('never contacts the server about other channels', async () => {
  await open('&owner=/@someoneelse');
  await expect.poll(() => calls.length).toBeGreaterThan(0);
  await new Promise((r) => setTimeout(r, 1500));
  expect(calls.map((c) => c.path)).toEqual(['/v1/channels']);
});

test('does nothing during an ad or on an edited video', async () => {
  answer = { ...ready, durationMs: 300_000 };
  const page = await open();
  await expect.poll(() => calls.some((c) => c.path.endsWith('/segments'))).toBe(true);
  await playFrom(page, 9);
  await page.waitForTimeout(2500);
  expect(await time(page)).toBeLessThan(14);
});

test('shares nothing without consent', async () => {
  const page = await open();
  await playFrom(page, 9);
  await expect(panel(page)).toBeVisible();
  await page.close();
  await new Promise((r) => setTimeout(r, 1000));
  expect(calls.filter((c) => c.path === '/v1/events')).toEqual([]);
});

test('shares skips after a yes', async () => {
  const setup = await welcome();
  await setup.getByRole('button', { name: 'Share my skips' }).click();
  await expect(setup.getByRole('status')).toContainText('will be shared');
  const page = await open();
  await playFrom(page, 9);
  await expect(panel(page)).toBeVisible();
  await page.evaluate(() => window.dispatchEvent(new Event('pagehide')));
  await expect.poll(() => calls.find((c) => c.path === '/v1/events')).toBeTruthy();
  const { body } = calls.find((c) => c.path === '/v1/events')!;
  expect(body.videoId).toBe(ID);
  expect(body.clientId).toMatch(/^[0-9a-f-]{36}$/);
  expect(body.events).toContainEqual(expect.objectContaining({ kind: 'auto_skip', segmentId: 1 }));
});
