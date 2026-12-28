import type { ViewerEvent } from './types';

/** Repeated key presses closer together than this are one skip. */
const GROUP_MS = 1500;
/** Smaller jumps are corrections, not skips. */
const MIN_JUMP = 3;
const MIN_WATCHED = 5;

const ms = (seconds: number) => Math.max(0, Math.round(seconds * 1000));

interface Jump {
  from: number;
  to: number;
  method: 'keyboard' | 'scrub';
  at: number;
}

/** Turns playback into shareable events. Holds them until `take` is called. */
export class Recorder {
  private events: ViewerEvent[] = [];
  private jump: Jump | null = null;
  private watching: { from: number; to: number } | null = null;

  /** Playback reached `time` normally. */
  played(time: number, now: number) {
    this.settle(now);
    if (this.watching && time >= this.watching.to && time - this.watching.to < 3) {
      this.watching.to = time;
    } else {
      this.stopWatching();
      this.watching = { from: time, to: time };
    }
  }

  /** The viewer moved from one place to another. */
  seeked(from: number, to: number, method: Jump['method'], now: number) {
    this.stopWatching();
    if (this.jump && now - this.jump.at <= GROUP_MS) {
      this.jump = { ...this.jump, to, at: now };
    } else {
      this.finishJump();
      this.jump = { from, to, method, at: now };
    }
  }

  /** Something this extension did, or a button the viewer pressed in it. */
  add(kind: 'manual_skip' | 'auto_skip' | 'undo', from: number, to: number, segmentId: number) {
    this.stopWatching();
    if (ms(to) <= ms(from)) return;
    const event: ViewerEvent = { kind, fromMs: ms(from), toMs: ms(to), segmentId };
    if (kind === 'manual_skip') event.method = 'button';
    this.events.push(event);
  }

  /** Finishes a jump once no further key press can belong to it. */
  settle(now: number) {
    if (this.jump && now - this.jump.at > GROUP_MS) this.finishJump();
  }

  /** Everything recorded so far, at most 100 events as the API requires. */
  take(): ViewerEvent[] {
    this.finishJump();
    this.stopWatching();
    return this.events.splice(0, 100);
  }

  private finishJump() {
    const jump = this.jump;
    this.jump = null;
    if (jump && jump.to - jump.from >= MIN_JUMP) {
      this.events.push({
        kind: 'manual_skip',
        method: jump.method,
        fromMs: ms(jump.from),
        toMs: ms(jump.to),
      });
    }
  }

  private stopWatching() {
    const span = this.watching;
    this.watching = null;
    if (span && span.to - span.from >= MIN_WATCHED) {
      this.events.push({ kind: 'watched', fromMs: ms(span.from), toMs: ms(span.to) });
    }
  }
}
