import '@/assets/page.css';
import { browserAllowsSharing, settings } from '@/lib/settings';

const question = document.querySelector<HTMLElement>('#question')!;
const done = document.querySelector<HTMLElement>('#done')!;

question.addEventListener('click', async (event) => {
  const answer = (event.target as HTMLElement).dataset.share;
  if (!answer) return;
  const share = answer === 'yes' && (await browserAllowsSharing());
  await settings.setValue({ ...(await settings.getValue()), shareSkips: share });
  question.hidden = true;
  done.textContent = share
    ? 'Thanks. Your skips will be shared. You can close this tab.'
    : 'Nothing will be shared. You can close this tab.';
});
