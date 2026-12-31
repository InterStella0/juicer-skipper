import type { Settings } from './settings';
import type { Segment, VideoSegments } from './types';

/** Players round lengths differently; anything beyond this is another edit or an ad. */
const LENGTH_TOLERANCE = 2.5;
/** Land just before the video resumes, never after. */
const EARLY = 0.15;
/** Jumps shorter than this are not worth making. */
const WORTHWHILE = 1;

export type Decision =
  | { do: 'nothing' }
  | { do: 'skip'; segment: Segment; to: number }
  | { do: 'offer'; segment: Segment; to: number };

/** Decides what to do at each moment. Knows nothing about the page. */
export class Skipper {
  /** Segments the viewer chose to watch. */
  private readonly kept = new Set<number>();

  constructor(
    private readonly video: VideoSegments,
    private settings: Settings,
  ) {}

  update(settings: Settings) {
    this.settings = settings;
  }

  /** False during ads, and when the video was edited after it was analysed. */
  matches(duration: number): boolean {
    const { status, durationMs } = this.video;
    return (
      status === 'ready' &&
      durationMs !== undefined &&
      Math.abs(duration - durationMs / 1000) <= LENGTH_TOLERANCE
    );
  }

  at(time: number): Decision {
    const segment = this.segmentAt(time);
    if (this.settings.mode === 'off' || !segment || this.kept.has(segment.id)) return { do: 'nothing' };
    const to = segment.endMs / 1000 - EARLY;
    if (to - time < WORTHWHILE) return { do: 'nothing' };
    if (segment.endMs - segment.startMs < this.settings.minSeconds * 1000) return { do: 'nothing' };
    const wanted =
      segment.kind === 'talk_over' ? this.settings.skipTalkOver : segment.action === 'skip';
    if (wanted && this.settings.mode === 'auto') return { do: 'skip', segment, to };
    // Also when he seems to talk over a playing video: a zoom on his face hides that it is paused.
    return { do: 'offer', segment, to };
  }

  /** The viewer undid a skip, or moved into a segment themselves. */
  keep(segment: Segment) {
    this.kept.add(segment.id);
  }

  segmentAt(time: number): Segment | undefined {
    const ms = time * 1000;
    return this.video.segments.find((s) => ms >= s.startMs && ms < s.endMs);
  }
}
