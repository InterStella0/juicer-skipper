import './style.css';
import { api } from '@/lib/api';
import { Flag, type Send } from '@/lib/flag';
import { Session } from '@/lib/session';
import { settings } from '@/lib/settings';
import type { VideoSegments } from '@/lib/types';
import { Watcher } from '@/lib/watcher';
import * as youtube from '@/lib/youtube';

/** Waits between checks while a video is being analysed. */
const POLL_SECONDS = [15, 30, 60, 60, 120, 120, 300, 300, 300, 300];

export default defineContentScript({
  matches: ['https://www.youtube.com/*'],
  async main(ctx) {
    interface Current {
      videoId: string;
      stop: AbortController;
      session?: Session;
      /** The full analysis is missing, so looking for pauses here helps. */
      incomplete?: boolean;
      watcher?: Watcher;
      flag?: Flag;
    }
    let current: Current | null = null;

    const wait = (seconds: number) =>
      new Promise<void>((resolve) => ctx.setTimeout(resolve, seconds * 1000));

    /** The page fills in the channel some time after the address changes. */
    async function isSupported(videoId: string, signal: AbortSignal) {
      const channels = await api.channels();
      for (let i = 0; i < 40 && !signal.aborted; i++) {
        const channel = youtube.channelOf(videoId);
        if (channel) return channels.some((c) => c.id === channel || c.handle === channel);
        await wait(0.5);
      }
      return false;
    }

    /** Starts or stops looking for pauses in the video that is open. */
    function updateWatcher(wanted: boolean) {
      if (!current) return;
      const element = youtube.videoElement();
      if (!wanted || !current.incomplete) {
        current.watcher?.destroy();
        current.watcher = undefined;
      } else if (!current.watcher && element) {
        const { videoId } = current;
        current.watcher = new Watcher(element, (durationMs, pauses) => {
          api.pauses(videoId, durationMs, pauses).catch(() => {});
        });
      }
    }

    /** Notes the place in the video, for a report about it. */
    function beginReport(): Send | null {
      const element = youtube.videoElement();
      if (!current || !element || !Number.isFinite(element.duration) || youtube.adShowing()) return null;
      const { videoId, session } = current;
      const durationMs = Math.round(element.duration * 1000);
      const atMs = Math.min(durationMs, Math.round(element.currentTime * 1000));
      const segmentId = session?.segmentNow()?.id;
      return (problem) =>
        api.report(videoId, {
          problem,
          atMs,
          durationMs,
          // The server works out where a missed pause is.
          ...(problem !== 'missed_pause' && segmentId !== undefined && { segmentId }),
        });
    }

    async function noteStatus({ status, partial }: VideoSegments, signal: AbortSignal) {
      const { findPauses } = await settings.getValue();
      if (signal.aborted || !current) return;
      const missing = ['unknown', 'queued', 'running', 'failed'].includes(status) || !!partial;
      current.incomplete = missing && youtube.isReaction();
      updateWatcher(findPauses);
    }

    async function open(videoId: string, signal: AbortSignal) {
      if (!(await isSupported(videoId, signal)) || signal.aborted) return;
      let found = await api.segments(videoId);
      await noteStatus(found, signal);
      if (signal.aborted || !current) return;
      if (found.status === 'ready' || youtube.isReaction()) current.flag = new Flag(beginReport);
      if (found.status === 'unknown' || found.partial) await api.request(videoId);
      for (const seconds of POLL_SECONDS) {
        if (!['unknown', 'queued', 'running'].includes(found.status)) break;
        await wait(seconds);
        if (signal.aborted) return;
        found = await api.segments(videoId);
        await noteStatus(found, signal);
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
      current?.watcher?.destroy();
      current?.flag?.destroy();
      current = videoId ? { videoId, stop: new AbortController() } : null;
      if (current) {
        // The player works as usual when the service cannot be reached.
        open(current.videoId, current.stop.signal).catch((e) => console.debug('Juicer Skipper:', e));
      }
    }

    settings.watch((value) => {
      current?.session?.update(value);
      updateWatcher(value.findPauses);
    });
    ctx.addEventListener(document, 'yt-navigate-finish' as keyof DocumentEventMap, navigate);
    ctx.onInvalidated(() => {
      current?.session?.destroy();
      current?.watcher?.destroy();
      current?.flag?.destroy();
    });
    navigate();
  },
});
