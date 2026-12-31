import { readFileSync } from 'node:fs';
import { type BrowserContext, chromium, expect, type Page, test } from '@playwright/test';

const ID = 'xeEUPV25hcI';
const build = new URL('../.output/chrome-mv3', import.meta.url).pathname;
const watchPage = readFileSync(new URL('./watch.html', import.meta.url), 'utf8');

const clip = readFileSync(new URL('./clip.webm', import.meta.url));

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
let reportStatus: number;

test.beforeEach(async () => {
  calls = [];
  answer = ready;
  reportStatus = 202;
  context = await chromium.launchPersistentContext('', {
    channel: 'chromium',
    args: [`--disable-extensions-except=${build}`, `--load-extension=${build}`, '--autoplay-policy=no-user-gesture-required'],
  });
  await context.route('https://www.youtube.com/**', (route) =>
    route.request().url().endsWith('/clip.webm')
      ? route.fulfill({ contentType: 'video/webm', body: clip })
      : route.fulfill({ contentType: 'text/html', body: watchPage }));
  await context.route('http://localhost:8090/**', (route) => {
    const path = new URL(route.request().url()).pathname;
    calls.push({ path, body: route.request().postDataJSON() });
    if (path === '/v1/channels') return route.fulfill({ json: [{ id: 'UC1', handle: '@xqcow', name: 'xQc' }] });
    if (path.endsWith('/segments')) return route.fulfill({ json: answer });
    return route.fulfill({ status: path.endsWith('/reports') ? reportStatus : 202 });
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

test('offers a button when unsure, and for talk-over', async () => {
  const page = await open();
  await expect(page.locator('.juicer-skipper-mark')).toHaveCount(3);
  await playFrom(page, 49);
  await expect(panel(page)).toContainText('Paused to talk?');
  expect(await time(page)).toBeLessThan(55);
  await panel(page).getByRole('button', { name: 'Skip' }).click();
  await expect.poll(() => time(page)).toBeGreaterThan(59.8);
  // The Undo of that skip has to go first.
  await expect(panel(page)).toHaveCount(0, { timeout: 8000 });
  await playFrom(page, 79);
  await expect(panel(page)).toContainText('Just talking?');
  expect(await time(page)).toBeLessThan(85);
  await panel(page).getByRole('button', { name: 'Skip' }).click();
  await expect.poll(() => time(page)).toBeGreaterThan(89.8);
});

test('keeps Undo when talk-over follows a skip, then offers a button', async () => {
  const [pause, button] = ready.segments;
  const after = { id: 4, startMs: 30_000, endMs: 45_000, kind: 'talk_over', action: 'marker' };
  answer = { ...ready, segments: [pause, after, button] };
  const page = await open();
  await expect(page.locator('.juicer-skipper-mark')).toHaveCount(3);
  await playFrom(page, 9);
  await expect(panel(page)).toContainText('Skipped 20s');
  await page.waitForTimeout(3000);
  await expect(panel(page)).toContainText('Skipped 20s');
  await expect(panel(page)).toContainText('Just talking?');
});

test('asks at every pause when set to ask', async () => {
  const id = (await welcome()).url().split('/')[2];
  const page = await open();
  await expect(page.locator('.juicer-skipper-mark')).toHaveCount(3);
  const popup = await context.newPage();
  await popup.goto(`chrome-extension://${id}/popup.html`);
  await expect(popup.getByRole('radio', { name: 'Auto' })).toBeChecked();
  await expect(popup.getByRole('link', { name: 'juicer.queeniemella.cc' })).toHaveAttribute('href', 'https://juicer.queeniemella.cc/');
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

const unknown = { videoId: ID, status: 'unknown', segments: [] };
const reports = () => calls.filter((c) => c.path === `/v1/videos/${ID}/pauses`);
/** Watches the clip with a frozen picture from 12 to 20 seconds, then leaves. */
const watchClip = async () => {
  const page = await open('&clip');
  await expect.poll(() => calls.some((c) => c.path.endsWith('/segments'))).toBe(true);
  await page.waitForTimeout(500);
  await page.evaluate(() => {
    const v = document.querySelector('video')!;
    v.playbackRate = 2;
    return v.play();
  });
  await expect.poll(() => time(page), { timeout: 25_000 }).toBeGreaterThan(31.5);
  await page.evaluate(() => window.dispatchEvent(new Event('pagehide')));
  await page.waitForTimeout(500);
};

test('looks for pauses only after a yes', async () => {
  answer = unknown;
  await watchClip();
  expect(reports()).toEqual([]);
});

test('finds a pause in the picture and shares only its times', async () => {
  answer = unknown;
  const setup = await welcome();
  await setup.getByRole('button', { name: 'Help find pauses' }).click();
  await expect(setup.getByRole('status')).toContainText('help find pauses');
  await watchClip();
  expect(reports()).toHaveLength(1);
  const { body } = reports()[0]!;
  expect(Object.keys(body).sort()).toEqual(['clientId', 'durationMs', 'pauses']);
  expect(body.pauses).toHaveLength(1);
  expect(Math.abs(body.pauses[0].startMs - 12_000)).toBeLessThanOrEqual(500);
  expect(Math.abs(body.pauses[0].endMs - 20_000)).toBeLessThanOrEqual(500);
});

test('does not look when the server has analysed the video', async () => {
  const setup = await welcome();
  await setup.getByRole('button', { name: 'Help find pauses' }).click();
  await expect(setup.getByRole('status')).toContainText('help find pauses');
  answer = { ...ready, durationMs: 32_000, segments: [] };
  await watchClip();
  expect(reports()).toEqual([]);
});

const flag = (page: Page) => page.getByRole('button', { name: 'Report a problem with Juicer Skipper' });
const flagged = () => calls.filter((c) => c.path === `/v1/videos/${ID}/reports`).map((c) => c.body);

test('the flag reports the skip that just happened, and nothing about the viewer', async () => {
  const page = await open();
  await playFrom(page, 9);
  await expect(panel(page)).toContainText('Skipped 20s');
  await flag(page).click();
  await page.waitForTimeout(1000);
  expect(flagged()).toEqual([]);
  await page.getByRole('button', { name: 'Skipped something good' }).click();
  await expect(page.locator('.juicer-skipper-menu')).toContainText('Reported. Thanks!');
  expect(flagged()).toEqual([{ problem: 'wrong_skip', atMs: expect.any(Number), durationMs: 120_000, segmentId: 1 }]);
  // The moment the list opened, not when an answer was picked.
  expect(flagged()[0].atMs).toBeLessThan((await time(page)) * 1000 - 900);
  await expect(page.locator('.juicer-skipper-menu')).toHaveCount(0);
});

test('a missed pause is reported by its time, also before a video is analysed', async () => {
  answer = unknown;
  const page = await open();
  await flag(page).click();
  await page.getByRole('button', { name: 'Missed a pause' }).click();
  await expect.poll(flagged).toEqual([{ problem: 'missed_pause', atMs: 0, durationMs: 120_000 }]);
});

test('the list closes on Escape or a click elsewhere, and says when sending fails', async () => {
  reportStatus = 503;
  const page = await open();
  const menu = page.locator('.juicer-skipper-menu');
  await flag(page).click();
  await expect(page.getByRole('button', { name: 'Skipped something good' })).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);
  await expect(flag(page)).toBeFocused();
  await flag(page).click();
  await page.locator('video').click({ position: { x: 20, y: 20 } });
  await expect(menu).toHaveCount(0);
  await flag(page).click();
  await page.getByRole('button', { name: 'Skipped something good' }).click();
  await expect(menu).toContainText('Couldn’t send it');
});

test('asks what was wrong with the times, about the skip and not the part it landed in', async () => {
  const [pause, button] = ready.segments;
  const after = { id: 4, startMs: 29_800, endMs: 45_000, kind: 'talk_over', action: 'marker' };
  answer = { ...ready, segments: [pause, after, button] };
  const page = await open();
  await playFrom(page, 9);
  await expect(panel(page)).toContainText('Skipped 20s');
  await page.waitForTimeout(500);
  await flag(page).click();
  await page.getByRole('button', { name: 'Skip started or ended wrong' }).click();
  expect(flagged()).toEqual([]);
  await expect(page.getByRole('button', { name: 'Started too early' })).toBeFocused();
  await page.getByRole('button', { name: 'Ended too late' }).click();
  await expect(page.locator('.juicer-skipper-menu')).toContainText('Reported. Thanks!');
  expect(flagged()).toEqual([{ problem: 'ends_late', atMs: expect.any(Number), durationMs: 120_000, segmentId: 1 }]);
});

test('is under the video on supported channels only, and comes back if YouTube rebuilds the row', async () => {
  const other = await open('&owner=/@someoneelse');
  await other.waitForTimeout(1500);
  await expect(flag(other)).toHaveCount(0);
  const page = await open();
  await expect(flag(page)).toHaveCount(1);
  await expect(page.locator('#movie_player').getByRole('button')).toHaveCount(0);
  await page.evaluate(() => document.querySelector('#actions')!.replaceChildren(document.createElement('ytd-menu-renderer')));
  await expect(flag(page)).toHaveCount(1);
});

test('asks to wait when an ad is showing', async () => {
  const page = await open();
  await expect(flag(page)).toBeVisible();
  await page.evaluate(() => document.querySelector('#movie_player')!.classList.add('ad-showing'));
  await flag(page).click();
  await expect(page.locator('.juicer-skipper-menu')).toContainText('not an ad');
  await expect(page.locator('.juicer-skipper-menu button')).toHaveCount(0);
});

test('follows YouTube between its light and dark theme', async () => {
  const page = await open();
  await flag(page).click();
  const colour = () => page.locator('.juicer-skipper-menu').evaluate((menu) => getComputedStyle(menu).backgroundColor);
  expect(await colour()).toBe('rgb(255, 255, 255)');
  await page.evaluate(() => document.documentElement.setAttribute('dark', ''));
  expect(await colour()).toBe('rgb(26, 26, 26)');
  // Under its button, though it is attached elsewhere.
  const [button, menu] = await Promise.all([flag(page).boundingBox(), page.locator('.juicer-skipper-menu').boundingBox()]);
  expect(menu!.x).toBeCloseTo(button!.x, 0);
  expect(menu!.y).toBeGreaterThanOrEqual(button!.y + button!.height);
});
