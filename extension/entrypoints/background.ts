import { channels } from '@/lib/channels';
import { clientId, settings } from '@/lib/settings';
import type { Channel, Message } from '@/lib/types';

const call = (path: string, init?: RequestInit) =>
  fetch(`${__API_URL__}/v1${path}`, {
    credentials: 'omit',
    signal: AbortSignal.timeout(15_000),
    ...init,
  });

/** Finishes even if the page is closing. */
const send = (path: string, body: string) =>
  call(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body, keepalive: true });

async function loadChannels(): Promise<Channel[]> {
  const response = await call('/channels');
  if (!response.ok) throw new Error(`channels: ${response.status}`);
  return response.json();
}

async function handle(message: Message): Promise<unknown> {
  switch (message.type) {
    case 'channels':
      return channels(loadChannels);
    case 'segments':
      return (await call(`/videos/${message.videoId}/segments`)).json();
    case 'request':
      return (await call(`/videos/${message.videoId}/request`, { method: 'POST' })).ok;
    case 'events': {
      // Checked here too, so nothing leaves without consent whatever the page does.
      if ((await settings.getValue()).shareSkips !== true) return false;
      const body = JSON.stringify({
        videoId: message.videoId,
        clientId: await clientId(),
        events: message.events,
      });
      return (await send('/events', body)).ok;
    }
    case 'pauses': {
      if (!(await settings.getValue()).findPauses) return false;
      const { videoId, durationMs, pauses } = message;
      const body = JSON.stringify({ clientId: await clientId(), durationMs, pauses });
      return (await send(`/videos/${videoId}/pauses`, body)).ok;
    }
    case 'report':
      // The viewer pressed the button that sends this, so it needs no setting. It has no client ID.
      return (await send(`/videos/${message.videoId}/reports`, JSON.stringify(message.report))).ok;
  }
}

export default defineBackground(() => {
  browser.runtime.onInstalled.addListener(({ reason }) => {
    if (reason === 'install') browser.tabs.create({ url: browser.runtime.getURL('/welcome.html') });
  });
  browser.runtime.onMessage.addListener((message: Message, sender, reply) => {
    if (sender.id !== browser.runtime.id) return;
    handle(message).then(
      (value) => reply({ value }),
      (error) => reply({ error: String(error) }),
    );
    return true; // Keeps the channel open for the reply.
  });
});
