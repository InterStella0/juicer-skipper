import { expect, it, vi } from 'vitest';
import { channels, FRESH_MS } from './channels';

const list = (handle: string) => [{ id: 'UC1', handle, name: 'xQc' }];

it('asks for the channels again only when the list is old', async () => {
  const load = vi.fn().mockResolvedValueOnce(list('@a')).mockResolvedValueOnce(list('@b'));
  expect(await channels(load, 0)).toEqual(list('@a'));
  expect(await channels(load, FRESH_MS - 1)).toEqual(list('@a'));
  expect(load).toHaveBeenCalledTimes(1);
  expect(await channels(load, FRESH_MS)).toEqual(list('@b'));

  const down = () => Promise.reject(new Error('down'));
  expect(await channels(down, 3 * FRESH_MS)).toEqual(list('@b'));
});
