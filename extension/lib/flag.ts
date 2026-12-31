import type { Problem } from './types';
import * as youtube from './youtube';

const PREFIX = 'juicer-skipper';
const TIMING: [Problem, string][] = [
  ['starts_early', 'Started too early'],
  ['starts_late', 'Started too late'],
  ['ends_early', 'Ended too early'],
  ['ends_late', 'Ended too late'],
];

/** Sends the problem the viewer picked. */
export type Send = (problem: Problem) => Promise<boolean>;

/** The logo under the video, beside YouTube's own buttons, which opens a short list of problems to report. */
export class Flag {
  private readonly button = document.createElement('button');
  private readonly stop = new AbortController();
  private readonly mountTimer: number;
  /** Holds the list. YouTube's row of buttons would cut it off. */
  private readonly holder = document.createElement('div');
  private menu: HTMLElement | null = null;
  private closeTimer = 0;

  /** `begin` runs when the list opens, so a report is about that moment and not a later one. */
  constructor(private readonly begin: () => Send | null) {
    const { button, holder } = this;
    button.className = `${PREFIX}-report`;
    holder.className = `${PREFIX}-holder`;
    button.type = 'button';
    button.title = 'Report a problem with Juicer Skipper';
    button.setAttribute('aria-label', button.title);
    button.setAttribute('aria-expanded', 'false');
    button.append(logo());
    button.addEventListener('click', () => (this.menu ? this.close() : this.open()));
    // YouTube has shortcuts for keys such as Space.
    const key = (event: KeyboardEvent) => {
      event.stopPropagation();
      if (this.menu && event.key === 'Escape') this.close(true);
    };
    for (const part of [button, holder] as HTMLElement[]) {
      part.addEventListener('keydown', key);
      part.addEventListener('keyup', key);
    }
    const on = { signal: this.stop.signal, capture: true };
    document.addEventListener('pointerdown', (event) => {
      const target = event.target as Node;
      if (!button.contains(target) && !holder.contains(target)) this.close();
    }, on);
    // The buttons move, and the list would stay behind.
    window.addEventListener('resize', () => this.close(), on);
    this.mount();
    // YouTube may build this row late, or again.
    this.mountTimer = window.setInterval(() => this.mount(), 1000);
  }

  destroy() {
    clearInterval(this.mountTimer);
    this.stop.abort();
    this.close();
    this.button.remove();
    this.holder.remove();
  }

  private mount() {
    const row = youtube.actions();
    const buttons = youtube.actionButtons();
    if (!row || !buttons) return;
    if (this.button.parentElement !== buttons) buttons.prepend(this.button);
    if (this.holder.parentElement !== row) row.prepend(this.holder);
  }

  private open() {
    const send = this.begin();
    const menu = document.createElement('div');
    menu.className = `${PREFIX}-menu`;
    menu.setAttribute('role', 'group');
    if (send) {
      const report = (problem: Problem) => () => this.report(menu, send, problem);
      ask(menu, 'What did Juicer Skipper get wrong?', [
        ['Skipped something good', report('wrong_skip')],
        ['Missed a pause', report('missed_pause')],
        ['Skip started or ended wrong', () => {
          ask(menu, 'What was wrong with the skip?', TIMING.map(([problem, text]) => [text, report(problem)]));
          menu.querySelector('button')!.focus({ preventScroll: true });
        }],
      ]);
    } else {
      menu.append(status('Try again when the video is playing, not an ad.'));
    }
    this.holder.append(menu);
    const [from, to] = [this.holder, this.button].map((part) => part.getBoundingClientRect());
    menu.style.left = `${to!.left - from!.left}px`;
    menu.style.top = `${to!.bottom - from!.top + 8}px`;
    this.menu = menu;
    this.button.setAttribute('aria-expanded', 'true');
    menu.querySelector('button')?.focus({ preventScroll: true });
  }

  private async report(menu: HTMLElement, send: Send, problem: Problem) {
    const result = status('Sending…');
    menu.replaceChildren(result);
    const sent = await send(problem).catch(() => false);
    result.textContent = sent ? 'Reported. Thanks!' : 'Couldn’t send it. Try again later.';
    if (this.menu === menu) this.closeTimer = window.setTimeout(() => this.close(), 3000);
  }

  private close(refocus = false) {
    clearTimeout(this.closeTimer);
    this.menu?.remove();
    this.menu = null;
    this.button.setAttribute('aria-expanded', 'false');
    if (refocus) this.button.focus({ preventScroll: true });
  }
}

/** Fills the list with a question and its answers. */
function ask(menu: HTMLElement, question: string, answers: [string, () => void][]) {
  const title = document.createElement('p');
  title.textContent = question;
  menu.setAttribute('aria-label', question);
  menu.replaceChildren(title, ...answers.map(([text, onPress]) => {
    const choice = document.createElement('button');
    choice.type = 'button';
    choice.textContent = text;
    choice.addEventListener('click', onPress);
    return choice;
  }));
}

function status(text: string) {
  const line = document.createElement('p');
  line.setAttribute('role', 'status');
  line.textContent = text;
  return line;
}

/** Built by hand, because YouTube forbids turning text into HTML. The stylesheet colours it. */
function logo() {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '15 14 100 100');
  svg.setAttribute('aria-hidden', 'true');
  for (const d of ['M24 34v60l40-30z', 'M66 34v60l40-30z']) {
    const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    path.setAttribute('d', d);
    svg.append(path);
  }
  return svg;
}
