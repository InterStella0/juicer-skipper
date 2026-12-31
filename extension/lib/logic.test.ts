import { describe, expect, it } from 'vitest';
import { type Motion, pauses } from './detect';
import { brightness, compare, HEIGHT, WIDTH } from './motion';
import { Recorder } from './recorder';
import { defaults, fromSwitch, type Settings } from './settings';
import { Skipper } from './skipper';
import type { Segment, VideoSegments } from './types';

const segment = (over: Partial<Segment> = {}): Segment => ({
  id: 1, startMs: 10_000, endMs: 30_000, kind: 'paused_talk', action: 'skip', ...over,
});
const video = (...segments: Segment[]): VideoSegments => ({
  videoId: 'xeEUPV25hcI', status: 'ready', durationMs: 600_000, segments,
});
const skipper = (s: Segment, settings: Partial<Settings> = {}) =>
  new Skipper(video(s), { ...defaults, ...settings });

describe('Skipper', () => {
  it('skips to just before the video resumes', () => {
    const decision = skipper(segment()).at(10.1);
    expect(decision).toMatchObject({ do: 'skip', to: 29.85 });
    expect(skipper(segment()).at(9.9).do).toBe('nothing');
    expect(skipper(segment()).at(29.5).do).toBe('nothing');
  });

  it('offers a button when unsure', () => {
    expect(skipper(segment({ action: 'button' })).at(12).do).toBe('offer');
  });

  it('only offers a button for talking over the video, unless told to skip it', () => {
    const over = segment({ kind: 'talk_over', action: 'marker' });
    expect(skipper(over).at(12).do).toBe('offer');
    expect(skipper(over, { mode: 'off' }).at(12).do).toBe('nothing');
    expect(skipper(over, { skipTalkOver: true }).at(12).do).toBe('skip');
  });

  it('only offers a button when set to ask', () => {
    const over = segment({ kind: 'talk_over', action: 'marker' });
    expect(skipper(segment(), { mode: 'ask' }).at(12).do).toBe('offer');
    expect(skipper(over, { mode: 'ask' }).at(12).do).toBe('offer');
    expect(skipper(over, { mode: 'ask', skipTalkOver: true }).at(12).do).toBe('offer');
  });

  it('keeps the choice made with the old on/off switch', () => {
    const { mode, ...rest } = defaults;
    expect(fromSwitch({ ...rest, enabled: true })).toEqual({ ...defaults, mode: 'auto' });
    expect(fromSwitch({ ...rest, enabled: false })).toEqual({ ...defaults, mode: 'off' });
    expect(fromSwitch({ ...defaults, mode: 'ask' })).toEqual({ ...defaults, mode: 'ask' });
  });

  it('respects the off switch, the minimum length and an undo', () => {
    expect(skipper(segment(), { mode: 'off' }).at(12).do).toBe('nothing');
    expect(skipper(segment(), { minSeconds: 30 }).at(12).do).toBe('nothing');
    const s = skipper(segment());
    s.keep(segment());
    expect(s.at(12).do).toBe('nothing');
  });

  it('does nothing during an ad or on an edited video', () => {
    const s = skipper(segment());
    expect(s.matches(600.9)).toBe(true);
    expect(s.matches(15)).toBe(false);
    expect(s.matches(NaN)).toBe(false);
  });
});

describe('Recorder', () => {
  it('groups repeated key presses into one skip', () => {
    const r = new Recorder();
    r.seeked(100, 105, 'keyboard', 0);
    r.seeked(105, 110, 'keyboard', 400);
    r.seeked(110, 115, 'keyboard', 800);
    expect(r.take()).toEqual([
      { kind: 'manual_skip', method: 'keyboard', fromMs: 100_000, toMs: 115_000 },
    ]);
  });

  it('keeps separate skips apart and ignores rewinds', () => {
    const r = new Recorder();
    r.seeked(100, 130, 'scrub', 0);
    r.seeked(200, 230, 'scrub', 60_000);
    r.seeked(230, 210, 'scrub', 120_000);
    expect(r.take()).toHaveLength(2);
  });

  it('records what was watched, split at jumps', () => {
    const r = new Recorder();
    for (let t = 0; t <= 20; t += 0.25) r.played(t, t * 1000);
    r.seeked(20, 60, 'scrub', 20_000);
    for (let t = 60; t <= 70; t += 0.25) r.played(t, (t - 40) * 1000);
    expect(r.take()).toEqual([
      { kind: 'watched', fromMs: 0, toMs: 20_000 },
      { kind: 'manual_skip', method: 'scrub', fromMs: 20_000, toMs: 60_000 },
      { kind: 'watched', fromMs: 60_000, toMs: 70_000 },
    ]);
    expect(r.take()).toEqual([]);
  });
});

describe('pauses', () => {
  /** Builds motion from [seconds, typical, busiest] pieces, four samples a second. */
  const picture = (...parts: [number, number, number][]): Motion[] =>
    parts.flatMap(([seconds, typical, busiest]) =>
      Array.from({ length: seconds * 4 }, () => ({ typical, busiest })));

  it('finds a frozen picture', () => {
    expect(pauses(picture([20, 8, 20], [10, 0, 0.1], [20, 8, 20]))).toEqual([
      { startMs: 20_000, endMs: 30_000 },
    ]);
  });

  it('finds a slow zoom, but not a scene that barely moves', () => {
    const zoom = picture([20, 8, 20], [20, 0.8, 4], [20, 8, 20]);
    expect(pauses(zoom)).toHaveLength(1);
    const cars = zoom.map((m, i) =>
      i >= 80 && i < 160 ? { typical: 0.3, busiest: [0.7, 2.8, 1.2, 2.1][i % 4]! } : m);
    expect(pauses(cars)).toEqual([]);
  });

  it('ignores a flicker inside a pause', () => {
    const flicker = picture([20, 8, 20], [10, 0, 0], [0.5, 8, 20], [10, 0, 0], [20, 8, 20]);
    expect(pauses(flicker)).toEqual([{ startMs: 20_000, endMs: 40_500 }]);
  });

  it('leaves out short stills, outros and pauses seen only in part', () => {
    expect(pauses(picture([1, 8, 20], [10, 0, 0], [20, 8, 20]))).toEqual([]);
    expect(pauses(picture([20, 8, 20], [4, 0, 0], [20, 8, 20]))).toEqual([]);
    expect(pauses(picture([20, 8, 20], [60, 0, 0]))).toEqual([]);
    expect(pauses(picture([20, 8, 20], [10, 0, 0], [5, 8, 20]))).toEqual([]);
  });
});

describe('motion', () => {
  const frame = (paint: (x: number, y: number) => number) => {
    const rgba = new Uint8ClampedArray(WIDTH * HEIGHT * 4).fill(255);
    for (let i = 0; i < WIDTH * HEIGHT; i++) {
      rgba.fill(paint(i % WIDTH, Math.floor(i / WIDTH)), i * 4, i * 4 + 3);
    }
    return brightness(rgba);
  };

  it('ignores the half with the facecam and chat', () => {
    const still = frame(() => 100);
    expect(compare(still, frame((x) => (x < WIDTH / 2 ? 200 : 100)))).toEqual({ typical: 0, busiest: 0 });
    expect(compare(still, frame((x) => (x < WIDTH / 2 ? 100 : 104)))).toEqual({ typical: 4, busiest: 4 });
  });

  it('tells a busy corner from a moving picture', () => {
    const corner = frame((x, y) => (x >= 260 && y < 60 ? 150 : 100));
    expect(compare(frame(() => 100), corner)).toEqual({ typical: 0, busiest: 50 });
  });
});
