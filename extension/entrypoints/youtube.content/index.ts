import './style.css';
import { api } from '@/lib/api';
import { Session } from '@/lib/session';
import { settings } from '@/lib/settings';
import type { Channel } from '@/lib/types';
import * as youtube from '@/lib/youtube';

/** Waits between checks while a video is being analysed. */
const POLL_SECONDS = [15, 30, 60, 60, 120, 120, 300, 300, 300, 300];

export default defineContentScript({
  matches: ['https://www.youtube.com/*'],
  async main(ctx) {
    let current: { videoId: string; stop: AbortController; session?: Session } | null = null;
    let channels: Channel[] | null = null;

    const wait = (seconds: number) =>
      new Promise<void>((resolve) => ctx.setTimeout(resolve, seconds * 1000));

    /** The page fills in the channel some time after the address changes. */
    async function isSupported(videoId: string, signal: AbortSignal) {
      channels ??= await api.channels();
      for (let i = 0; i < 40 && !signal.aborted; i++) {
        const channel = youtube.channelOf(videoId);
        if (channel) return channels.some((c) => c.id === channel || c.handle === channel);
        await wait(0.5);
      }
      return false;
    }

    async function open(videoId: string, signal: AbortSignal) {
      if (!(await isSupported(videoId, signal)) || signal.aborted) return;
      let found = await api.segments(videoId);
      if (found.status === 'unknown') await api.request(videoId);
      for (const seconds of POLL_SECONDS) {
        if (!['unknown', 'queued', 'running'].includes(found.status)) break;
        await wait(seconds);
        if (signal.aborted) return;
        found = await api.segments(videoId);
      }
      const chosen = await settings.getValue();
      const element = youtube.videoElement();
      // Nothing may wait between this check and the assignment.
      if (signal.aborted || found.status !== 'ready' || !element || !current) return;
      current.session = new Session(element, found, chosen);
    }

    function navigate() {
      const videoId = youtube.videoIdFromUrl();
      if (videoId === (current?.videoId ?? null)) return;
      current?.stop.abort();
      current?.session?.destroy();
      current = videoId ? { videoId, stop: new AbortController() } : null;
      if (current) {
        // The player works as usual when the service cannot be reached.
        open(current.videoId, current.stop.signal).catch((e) => console.debug('Juicer Skipper:', e));
      }
    }

    settings.watch((value) => current?.session?.update(value));
    ctx.addEventListener(document, 'yt-navigate-finish' as keyof DocumentEventMap, navigate);
    ctx.onInvalidated(() => current?.session?.destroy());
    navigate();
  },
});
