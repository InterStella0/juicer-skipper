import { storage } from 'wxt/utils/storage';

/** Skip pauses, offer a button at each one, or do nothing. */
export type Mode = 'auto' | 'ask' | 'off';

export interface Settings {
  mode: Mode;
  /** Also skip talking over a playing video, which loses some of that video. */
  skipTalkOver: boolean;
  /** Leave remarks shorter than this alone. */
  minSeconds: number;
  /** null until the viewer has answered; nothing is shared until this is true. */
  shareSkips: boolean | null;
  /** Look for pauses in the picture while watching, and share their times. */
  findPauses: boolean;
}

export const defaults: Settings = {
  mode: 'auto',
  skipTalkOver: false,
  minSeconds: 2,
  shareSkips: null,
  findPauses: false,
};

/** Version 1 had an on/off switch. New installs also pass through here, already with a mode. */
export const fromSwitch = ({ enabled, ...rest }: any): Settings => ({
  mode: enabled === false ? 'off' : 'auto',
  ...rest,
});

export const settings = storage.defineItem<Settings>('local:settings', {
  fallback: defaults,
  version: 3,
  migrations: { 2: fromSwitch, 3: (old: Settings): Settings => ({ ...old, findPauses: false }) },
});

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
export async function browserAllows(data: 'websiteActivity' | 'websiteContent'): Promise<boolean> {
  if (!import.meta.env.FIREFOX) return true;
  const permission = { data_collection: [data] };
  return browser.permissions.request(permission as Browser.permissions.Permissions);
}
