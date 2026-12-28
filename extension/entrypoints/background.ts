import { clientId, settings } from '@/lib/settings';
import type { Message } from '@/lib/types';

const call = (path: string, init?: RequestInit) =>
  fetch(`${__API_URL__}/v1${path}`, {
    credentials: 'omit',
    signal: AbortSignal.timeout(15_000),
    ...init,
  });

async function handle(message: Message): Promise<unknown> {
  switch (message.type) {
    case 'channels':
      return (await call('/channels')).json();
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
      const headers = { 'Content-Type': 'application/json' };
      return (await call('/events', { method: 'POST', headers, body, keepalive: true })).ok;
    }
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
