import * as youtube from './youtube';
import type { Segment } from './types';

const PREFIX = 'juicer-skipper';

/** Markers on the progress bar, and one small panel over the player. */
export class Overlay {
  private bar: HTMLElement | null = null;
  private panel: HTMLElement | null = null;
  private timer: number | undefined;

  /** Safe to call often; redraws only if YouTube replaced its progress bar. */
  mark(segments: Segment[], duration: number) {
    const host = youtube.progressBar();
    if (!host || (this.bar?.isConnected && this.bar.parentElement === host)) return;
    this.bar?.remove();
    this.bar = document.createElement('div');
    this.bar.className = `${PREFIX}-bar`;
    for (const s of segments) {
      const mark = document.createElement('div');
      mark.className = `${PREFIX}-mark ${PREFIX}-${s.action}`;
      mark.style.left = `${(s.startMs / 10 / duration).toFixed(3)}%`;
      mark.style.width = `${((s.endMs - s.startMs) / 10 / duration).toFixed(3)}%`;
      this.bar.append(mark);
    }
    host.append(this.bar);
  }

  /** Shows text and one button. Without `seconds` it stays until `hide`. */
  show(text: string, button: string, onPress: () => void, seconds?: number) {
    const host = youtube.player();
    if (!host) return;
    this.hide();
    const panel = document.createElement('div');
    panel.className = `${PREFIX}-panel`;
    panel.setAttribute('role', 'status');
    const label = document.createElement('span');
    label.textContent = text;
    const press = document.createElement('button');
    press.type = 'button';
    press.textContent = button;
    press.addEventListener('click', (event) => {
      event.stopPropagation();
      this.hide();
      onPress();
    });
    panel.append(label, press);
    host.append(panel);
    this.panel = panel;
    if (seconds) this.timer = window.setTimeout(() => this.hide(), seconds * 1000);
  }

  /** Whether the panel shown now goes away by itself. */
  get closing() {
    return this.timer !== undefined;
  }

  hide() {
    clearTimeout(this.timer);
    this.timer = undefined;
    this.panel?.remove();
    this.panel = null;
  }

  destroy() {
    this.hide();
    this.bar?.remove();
    this.bar = null;
  }
}
