import { storage } from 'wxt/utils/storage';
import type { Channel } from './types';

interface Saved {
  at: number;
  channels: Channel[];
}

/** New channels are rare, so a list this old will do. */
export const FRESH_MS = 6 * 60 * 60 * 1000;

const saved = storage.defineItem<Saved | null>('local:channels', { fallback: null });

/** The supported channels. An old list is better than none when the server cannot be reached. */
export async function channels(load: () => Promise<Channel[]>, now = Date.now()): Promise<Channel[]> {
  const old = await saved.getValue();
  if (old && Math.abs(now - old.at) < FRESH_MS) return old.channels;
  try {
    const list = await load();
    await saved.setValue({ at: now, channels: list });
    return list;
  } catch (error) {
    if (old) return old.channels;
    throw error;
  }
}
