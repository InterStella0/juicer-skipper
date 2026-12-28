import { storage } from 'wxt/utils/storage';

export interface Settings {
  enabled: boolean;
  /** Also skip talking over a playing video, which loses some of that video. */
  skipTalkOver: boolean;
  /** Leave remarks shorter than this alone. */
  minSeconds: number;
  /** null until the viewer has answered; nothing is shared until this is true. */
  shareSkips: boolean | null;
}

export const defaults: Settings = {
  enabled: true,
  skipTalkOver: false,
  minSeconds: 2,
  shareSkips: null,
};

export const settings = storage.defineItem<Settings>('local:settings', { fallback: defaults });

interface Client {
  id: string;
  created: number;
}

const client = storage.defineItem<Client | null>('local:client', { fallback: null });
const WEEK = 7 * 24 * 60 * 60 * 1000;

/** A random ID, replaced every week so visits cannot be linked for long. */
export async function clientId(now = Date.now()): Promise<string> {
  const current = await client.getValue();
  if (current && now - current.created < WEEK) return current.id;
  const fresh = { id: crypto.randomUUID(), created: now };
  await client.setValue(fresh);
  return fresh.id;
}

export const forgetClient = () => client.setValue(null);

/**
 * Firefox asks for its own permission before optional data may be sent. Call this
 * directly from a click, before waiting for anything else.
 */
export async function browserAllowsSharing(): Promise<boolean> {
  if (!import.meta.env.FIREFOX) return true;
  const permission = { data_collection: ['websiteActivity'] };
  return browser.permissions.request(permission as Browser.permissions.Permissions);
}
