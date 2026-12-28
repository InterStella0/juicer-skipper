declare global {
  const __API_URL__: string;
}

export interface Channel {
  id: string;
  /** Lowercase, starting with "@". */
  handle: string;
  name: string;
}

export interface Segment {
  id: number;
  startMs: number;
  endMs: number;
  kind: 'paused_talk' | 'talk_over';
  action: 'skip' | 'button' | 'marker';
}

export type Status =
  | 'unknown'
  | 'queued'
  | 'running'
  | 'ready'
  | 'not_reaction'
  | 'not_eligible'
  | 'failed';

export interface VideoSegments {
  videoId: string;
  status: Status;
  durationMs?: number;
  segments: Segment[];
}

export interface ViewerEvent {
  kind: 'manual_skip' | 'auto_skip' | 'undo' | 'watched';
  method?: 'keyboard' | 'scrub' | 'button';
  fromMs: number;
  toMs: number;
  segmentId?: number;
}

/** Sent from the page to the background script, which alone talks to the API. */
export type Message =
  | { type: 'channels' }
  | { type: 'segments'; videoId: string }
  | { type: 'request'; videoId: string }
  | { type: 'events'; videoId: string; events: ViewerEvent[] };
