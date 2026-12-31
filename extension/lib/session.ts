import { api } from './api';
import { Overlay } from './overlay';
import { Recorder } from './recorder';
import type { Settings } from './settings';
import { Skipper } from './skipper';
import type { Segment, VideoSegments } from './types';
import * as youtube from './youtube';

const FLUSH_MS = 60_000;
/** A report this long after a skip is no longer taken to be about it. */
const RECENT = 60;

/** Everything that happens while one analysed video is open. */
export class Session {
  private readonly skipper: Skipper;
  private readonly overlay = new Overlay();
  private readonly recorder = new Recorder();
  private readonly stop = new AbortController();
  private readonly flushTimer: number;
  /** Where playback last was, so a seek knows where it came from. */
  private last: number;
  /** The place we are seeking to, so our own seeks are not taken for the viewer's. */
  private ours: number | null = null;
  private offered: number | null = null;
  private arrowAt = 0;
  private skipped: Segment | null = null;

  constructor(
    private readonly element: HTMLVideoElement,
    private readonly data: VideoSegments,
    private settings: Settings,
  ) {
    this.skipper = new Skipper(data, settings);
    this.last = element.currentTime;
    const on = { signal: this.stop.signal };
    element.addEventListener('timeupdate', () => this.tick(), on);
    element.addEventListener('seeking', () => this.seeking(), on);
    document.addEventListener('keydown', (e) => this.keydown(e), { ...on, capture: true });
    window.addEventListener('pagehide', () => this.flush(), on);
    this.flushTimer = window.setInterval(() => this.flush(), FLUSH_MS);
    this.tick();
  }

  update(settings: Settings) {
    if (this.settings.shareSkips && !settings.shareSkips) this.recorder.take();
    this.settings = settings;
    this.skipper.update(settings);
  }

  destroy() {
    this.flush();
    this.stop.abort();
    clearInterval(this.flushTimer);
    this.overlay.destroy();
  }

  /**
   * The segment a report is about: the one just skipped, or else the one playing. A skip often
   * lands in the next segment, which is not the one the viewer means.
   */
  segmentNow(): Segment | undefined {
    if (!this.active) return undefined;
    const time = this.element.currentTime;
    const since = this.skipped ? time - this.skipped.endMs / 1000 : Infinity;
    return since > -1 && since < RECENT ? this.skipped! : this.skipper.segmentAt(time);
  }

  private get active() {
    return !youtube.adShowing() && this.skipper.matches(this.element.duration);
  }

  private tick() {
    if (!this.active || this.element.seeking) return;
    const time = this.element.currentTime;
    this.last = time;
    this.overlay.mark(this.data.segments, this.element.duration);
    if (this.element.paused) return;
    this.recorder.played(time, performance.now());

    const decision = this.skipper.at(time);
    if (decision.do === 'skip') {
      this.jump(decision.segment, time, decision.to, 'auto_skip');
    } else if (decision.do === 'offer') {
      // Undo stays its full time, even if the next part follows right after a skip.
      if (this.offered !== decision.segment.id && !this.overlay.closing) {
        this.offered = decision.segment.id;
        const { segment, to } = decision;
        const text = segment.kind === 'talk_over' ? 'Just talking?' : 'Paused to talk?';
        this.overlay.show(text, 'Skip', () =>
          this.jump(segment, this.element.currentTime, to, 'manual_skip'),
        );
      }
    } else if (this.offered !== null) {
      this.offered = null;
      this.overlay.hide();
    }
  }

  private jump(segment: Segment, from: number, to: number, kind: 'auto_skip' | 'manual_skip') {
    this.offered = null;
    this.skipped = segment;
    this.recorder.add(kind, from, to, segment.id);
    this.seekTo(to);
    this.overlay.show(`Skipped ${Math.round(to - from)}s`, 'Undo', () => {
      this.skipper.keep(segment);
      this.recorder.add('undo', from, to, segment.id);
      this.seekTo(from);
    }, 6);
  }

  private seekTo(time: number) {
    this.ours = time;
    this.element.currentTime = time;
  }

  private seeking() {
    const to = this.element.currentTime;
    if (this.ours !== null && Math.abs(to - this.ours) < 0.5) {
      this.ours = null;
      this.last = to;
      return;
    }
    if (!this.active) return;
    const now = performance.now();
    const method = now - this.arrowAt < 500 ? 'keyboard' : 'scrub';
    this.recorder.seeked(this.last, to, method, now);
    // Moving into a segment on purpose means wanting to watch it.
    const segment = this.skipper.segmentAt(to);
    if (segment) this.skipper.keep(segment);
    this.last = to;
  }

  private keydown(event: KeyboardEvent) {
    if (['ArrowRight', 'ArrowLeft', 'l', 'j'].includes(event.key)) this.arrowAt = performance.now();
  }

  private flush() {
    const events = this.recorder.take();
    if (events.length > 0 && this.settings.shareSkips === true) {
      api.events(this.data.videoId, events).catch(() => {});
    }
  }
}
