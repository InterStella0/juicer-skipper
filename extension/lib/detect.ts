/**
 * Finds pauses from how much the source picture moved. No page access.
 * It cannot tell who is talking, so the server only offers what it finds as a button.
 * The picture rules are the worker's (crates/worker/src/detect.rs): keep both in step.
 */

/** Samples per second. */
export const FPS = 4;

/** Typical tile motion below this may be a pause. Slow editor zooms reach about 1.3. */
const STILL = 1.5;
/** Busiest tile motion in a true freeze stays below this. */
const FROZEN = 0.5;
/** Largest 80th/20th percentile ratio of the constant motion made by a slow zoom. */
const STEADY = 1.5;
/** Cost, in log-likelihood, of changing state. Higher means longer pauses that ignore
 *  movement of up to half a second. */
const SWITCH_COST = 5;
/** Shorter stills are usually part of the source video. */
const MIN_LENGTH = 6;
/** Seconds that must be seen before a pause. Otherwise it had already begun. */
const LEAD_IN = 2;
/** The picture must move again within this many seconds, or it was an outro or a still page. */
const RESUME = 10;

/** Motion of the source picture during one sample. */
export interface Motion {
  /** Median tile. */
  typical: number;
  /** 90th percentile tile. */
  busiest: number;
}

export interface Pause {
  startMs: number;
  endMs: number;
}

/** `motion` must have no holes. Pauses whose start or end it does not show are left out. */
export function pauses(motion: Motion[]): Pause[] {
  const still = stillness(motion);
  return decode(still)
    .map((span) => trim(span, still))
    .filter(([a, b]) => a >= LEAD_IN * FPS && b - a >= MIN_LENGTH * FPS && resumes(still, b))
    .map(([a, b]) => ({ startMs: (a * 1000) / FPS, endMs: (b * 1000) / FPS }));
}

/** Whether nothing moves at all, or everything drifts at one constant rate (a slow zoom). */
export function stillness(motion: Motion[]): boolean[] {
  const calm = calmness(motion);
  const out = new Array<boolean>(calm.length).fill(false);
  for (let start = 0; start < calm.length; ) {
    let end = start;
    while (end < calm.length && calm[end]) end++;
    const run = motion.slice(start, end).map((m) => m.busiest);
    for (let i = 0; i < run.length; i++) {
      const wide = around(run, i, 3 * FPS);
      const steady = wide.length > 2 * FPS && percentile(wide, 80) <= STEADY * percentile(wide, 20);
      out[start + i] = percentile(around(run, i, FPS), 50) < FROZEN || steady;
    }
    start = Math.max(end, start + 1);
  }
  return out;
}

/** Low typical motion. One-sample spikes inside a calm stretch are compression refreshes. */
function calmness(motion: Motion[]): boolean[] {
  const raw = motion.map((m) => m.typical < STILL);
  return raw.map(
    (calm, i) =>
      calm ||
      (motion[i]!.typical < 6 && !!(raw[i - 2] && raw[i - 1] && raw[i + 1] && raw[i + 2])),
  );
}

const around = (values: number[], i: number, reach: number) =>
  values.slice(Math.max(0, i - reach), i + reach + 1).sort((a, b) => a - b);

const percentile = (sorted: number[], p: number) =>
  sorted[Math.floor((sorted.length * p) / 100)] ?? 0;

type Span = [from: number, to: number];

/** The stretches that are most likely paused (Viterbi). */
function decode(still: boolean[]): Span[] {
  let playing = 0;
  let paused = -SWITCH_COST;
  /** Per sample: whether each state was entered from the other one. */
  const entered: { playing: boolean; paused: boolean }[] = [];
  for (const s of still) {
    const switched = { playing: paused - SWITCH_COST > playing, paused: playing - SWITCH_COST > paused };
    [playing, paused] = [
      Math.max(playing, paused - SWITCH_COST) + Math.log(s ? 0.2 : 0.8),
      Math.max(paused, playing - SWITCH_COST) + Math.log(s ? 0.97 : 0.03),
    ];
    entered.push(switched);
  }
  const spans: Span[] = [];
  let inside = paused > playing;
  let end = still.length;
  for (let i = still.length - 1; i >= 0; i--) {
    if (!entered[i]![inside ? 'paused' : 'playing']) continue;
    if (inside) spans.unshift([i, end]);
    end = i;
    inside = !inside;
  }
  if (inside) spans.unshift([0, end]);
  return spans;
}

/** A skip never starts or ends on a moving picture. */
function trim([a, b]: Span, still: boolean[]): Span {
  while (a < b && !still[a]) a++;
  while (a < b && !still[b - 1]) b--;
  return [a, b];
}

/** Waits for the whole window, so more of the video cannot change the answer. */
function resumes(still: boolean[], end: number): boolean {
  const after = still.slice(end, end + RESUME * FPS);
  return after.length === RESUME * FPS && after.filter((s) => !s).length >= 2 * FPS;
}
