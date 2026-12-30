import { FPS, type Motion, type Pause, pauses } from './detect';
import { brightness, compare, HEIGHT, WIDTH } from './motion';
import { adShowing } from './youtube';

const REPORT_MS = 60_000;
/** The API takes this many pauses at once. */
const MAX_PAUSES = 100;

/**
 * Looks for pauses in the picture while the viewer watches. Pictures stay in memory
 * only until the next one is compared with them; nothing but times is reported.
 */
export class Watcher {
  private readonly canvas = new OffscreenCanvas(WIDTH, HEIGHT).getContext('2d', {
    willReadFrequently: true,
  })!;
  private readonly stop = new AbortController();
  private readonly timer: number;
  private frame: number;
  /** One entry per sample of the video; those not watched are missing. */
  private motion: (Motion | undefined)[] = [];
  private duration = 0;
  private last: { sample: number; time: number; picture: Uint8Array } | null = null;
  private reported: Pause[] = [];
  private changed = false;

  constructor(
    private readonly element: HTMLVideoElement,
    private readonly found: (durationMs: number, pauses: Pause[]) => void,
  ) {
    this.frame = element.requestVideoFrameCallback(this.look);
    this.timer = window.setInterval(() => this.report(), REPORT_MS);
    window.addEventListener('pagehide', () => this.report(), { signal: this.stop.signal });
  }

  destroy() {
    this.report();
    this.halt();
  }

  private halt() {
    this.element.cancelVideoFrameCallback(this.frame);
    clearInterval(this.timer);
    this.stop.abort();
  }

  private look = (_now: number, { mediaTime }: VideoFrameCallbackMetadata) => {
    this.frame = this.element.requestVideoFrameCallback(this.look);
    const { duration } = this.element;
    if (adShowing() || !Number.isFinite(duration)) {
      this.last = null;
      return;
    }
    // The player is reused, so this is another video.
    if (Math.abs(duration - this.duration) > 0.5) {
      this.duration = duration;
      this.motion = [];
      this.reported = [];
      this.last = null;
    }
    const sample = Math.floor(mediaTime * FPS);
    if (sample === this.last?.sample) return;

    let picture: Uint8Array;
    try {
      this.canvas.drawImage(this.element, 0, 0, WIDTH, HEIGHT);
      picture = brightness(this.canvas.getImageData(0, 0, WIDTH, HEIGHT).data);
    } catch {
      // Protected videos cannot be read.
      this.halt();
      return;
    }
    if (this.last && sample === this.last.sample + 1) {
      // Frames are not evenly spaced, and a slow zoom moves more in a longer gap.
      const scale = 1 / FPS / Math.max(0.1, mediaTime - this.last.time);
      const { typical, busiest } = compare(this.last.picture, picture);
      this.motion[sample] = { typical: typical * scale, busiest: busiest * scale };
      this.changed = true;
    }
    this.last = { sample, time: mediaTime, picture };
  };

  private report() {
    if (!this.changed) return;
    this.changed = false;
    const fresh: Pause[] = [];
    for (const { start, run } of this.runs()) {
      const offset = (start * 1000) / FPS;
      for (const pause of pauses(run)) {
        const moved = { startMs: pause.startMs + offset, endMs: pause.endMs + offset };
        const overlaps = (p: Pause) => p.startMs < moved.endMs && p.endMs > moved.startMs;
        if (!this.reported.some(overlaps)) fresh.push(moved);
      }
    }
    if (fresh.length === 0) return;
    this.reported.push(...fresh.slice(0, MAX_PAUSES));
    this.found(Math.round(this.duration * 1000), fresh.slice(0, MAX_PAUSES));
  }

  /** The stretches that were watched without a break. */
  private *runs(): Generator<{ start: number; run: Motion[] }> {
    let run: Motion[] = [];
    for (let i = 0; i <= this.motion.length; i++) {
      const motion = this.motion[i];
      if (motion) run.push(motion);
      else if (run.length > 0) {
        yield { start: i - run.length, run };
        run = [];
      }
    }
  }
}
