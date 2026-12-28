import '@/assets/page.css';
import { browserAllowsSharing, forgetClient, settings } from '@/lib/settings';

const form = document.querySelector<HTMLFormElement>('#settings')!;
const field = (name: string) => form.elements.namedItem(name) as HTMLInputElement;

const current = await settings.getValue();
field('enabled').checked = current.enabled;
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
    enabled: field('enabled').checked,
    skipTalkOver: field('skipTalkOver').checked,
    minSeconds,
    // Changing something else is not an answer to the sharing question.
    shareSkips: event.target === share ? share.checked : before.shareSkips,
  });
  if (!share.checked) await forgetClient();
});
