import type { Pause } from './detect';
import type { Channel, Message, Report, VideoSegments, ViewerEvent } from './types';

async function ask<T>(message: Message): Promise<T> {
  const reply = await browser.runtime.sendMessage(message);
  if (!reply || reply.error) throw new Error(reply?.error ?? 'no reply');
  return reply.value as T;
}

export const api = {
  channels: () => ask<Channel[]>({ type: 'channels' }),
  segments: (videoId: string) => ask<VideoSegments>({ type: 'segments', videoId }),
  request: (videoId: string) => ask<boolean>({ type: 'request', videoId }),
  events: (videoId: string, events: ViewerEvent[]) =>
    ask<boolean>({ type: 'events', videoId, events }),
  pauses: (videoId: string, durationMs: number, pauses: Pause[]) =>
    ask<boolean>({ type: 'pauses', videoId, durationMs, pauses }),
  report: (videoId: string, report: Report) => ask<boolean>({ type: 'report', videoId, report }),
};
