import '@/assets/page.css';
import { browserAllowsSharing, forgetClient, type Mode, settings } from '@/lib/settings';

const form = document.querySelector<HTMLFormElement>('#settings')!;
const field = (name: string) => form.elements.namedItem(name) as HTMLInputElement;

const mode = form.elements.namedItem('mode') as RadioNodeList;

const current = await settings.getValue();
mode.value = current.mode;
field('skipTalkOver').checked = current.skipTalkOver;
field('minSeconds').value = String(current.minSeconds);
field('shareSkips').checked = current.shareSkips === true;

form.addEventListener('submit', (event) => event.preventDefault());
form.addEventListener('change', async (event) => {
  const share = field('shareSkips');
  if (event.target === share && share.checked) share.checked = await browserAllowsSharing();
  const before = await settings.getValue();
  const minSeconds = Math.min(60, Math.max(2, field('minSeconds').valueAsNumber || 2));
  await settings.setValue({
    mode: mode.value as Mode,
    skipTalkOver: field('skipTalkOver').checked,
    minSeconds,
    // Changing something else is not an answer to the sharing question.
    shareSkips: event.target === share ? share.checked : before.shareSkips,
  });
  if (!share.checked) await forgetClient();
});
