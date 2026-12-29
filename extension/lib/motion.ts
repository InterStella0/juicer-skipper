/**
 * Measures how much the source picture moves, as the worker does
 * (crates/worker/src/motion.rs): keep both in step. No page access.
 */
import type { Motion } from './detect';

export const WIDTH = 320;
export const HEIGHT = 180;
const TILE = 20;
const COLS = WIDTH / TILE;
const ROWS = HEIGHT / TILE;

/** Brightness of the right half of the picture, which is never facecam or chat. */
export function brightness(rgba: Uint8ClampedArray): Uint8Array {
  const out = new Uint8Array((WIDTH / 2) * HEIGHT);
  let n = 0;
  for (let y = 0; y < HEIGHT; y++) {
    for (let x = WIDTH / 2; x < WIDTH; x++) {
      const i = (y * WIDTH + x) * 4;
      out[n++] = Math.round(0.299 * rgba[i]! + 0.587 * rgba[i + 1]! + 0.114 * rgba[i + 2]!);
    }
  }
  return out;
}

/** Mean brightness change per tile between two samples, as the median and 90th percentile tile. */
export function compare(a: Uint8Array, b: Uint8Array): Motion {
  const cols = COLS / 2;
  const tiles = new Array<number>(cols * ROWS).fill(0);
  for (let i = 0; i < a.length; i++) {
    const x = i % (WIDTH / 2);
    const y = (i - x) / (WIDTH / 2);
    tiles[Math.floor(y / TILE) * cols + Math.floor(x / TILE)]! += Math.abs(a[i]! - b[i]!);
  }
  const sorted = tiles.map((sum) => sum / (TILE * TILE)).sort((p, q) => p - q);
  return {
    typical: sorted[Math.floor(sorted.length / 2)]!,
    busiest: sorted[Math.floor((sorted.length * 9) / 10)]!,
  };
}
