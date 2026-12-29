import '@/assets/page.css';
import { browserAllows, settings } from '@/lib/settings';

const done = document.querySelector<HTMLElement>('#done')!;

const QUESTIONS = {
  shareSkips: { data: 'websiteActivity', yes: 'Your skips will be shared.', no: 'Your skips won’t be shared.' },
  findPauses: { data: 'websiteContent', yes: 'You’ll help find pauses.', no: 'It won’t look for pauses.' },
} as const;

for (const section of document.querySelectorAll<HTMLElement>('[data-question]')) {
  const name = section.dataset.question as keyof typeof QUESTIONS;
  const question = QUESTIONS[name];
  section.addEventListener('click', async (event) => {
    const { answer } = (event.target as HTMLElement).dataset;
    if (!answer) return;
    const yes = answer === 'yes' && (await browserAllows(question.data));
    await settings.setValue({ ...(await settings.getValue()), [name]: yes });
    section.hidden = true;
    const last = !document.querySelector('[data-question]:not([hidden])');
    done.textContent = question[yes ? 'yes' : 'no'] + (last ? ' You can close this tab.' : '');
  });
}
