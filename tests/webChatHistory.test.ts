import './helpers/workbenchDraftRuntime';
import { expect, it, vi } from 'vitest';
import type { ChatRequest } from '../apps/web/client/chatConversations';
import { chatHistory } from '../apps/web/client/chatHistory';
import { deferred } from './helpers/async';

const list = (...conversations: unknown[]) => ({ conversations });
const row = (id: string, title = 'Original', updatedAt = '2026-11-01T00:00:00.000Z') => ({ id, title, updatedAt });
function setup() {
  const request = vi.fn<(...args: unknown[]) => Promise<unknown>>();
  return { request, history: chatHistory(request as ChatRequest) };
}

it('preserves a renamed row when a previous history read returns late', async () => {
  const { request, history } = setup();
  const original = row('proof/a');
  const renamed = row(original.id, 'New title', '2026-11-02T00:00:00.000Z');
  request.mockResolvedValueOnce(list(original));
  expect(await history.refresh()).toBe('loaded');

  const prior = deferred<unknown>();
  request.mockReturnValueOnce(prior.promise).mockResolvedValueOnce({ conversation: renamed });
  const previousRead = history.refresh();
  expect(await history.rename(original.id, renamed.title)).toEqual(renamed);
  expect(request).toHaveBeenLastCalledWith('/api/conversations/proof%2Fa', {
    method: 'PATCH',
    body: '{"title":"New title"}',
  });
  prior.resolve(list(original));
  expect(await previousRead).toBeUndefined();
  expect(history.items).toEqual([renamed]);
});

it('reconciles a lost DELETE response without undoing a rename during the receipt read', async () => {
  const { request, history } = setup();
  const deleted = row('deleted'),
    kept = row('kept'),
    renamed = row(kept.id, 'Renamed');
  request.mockResolvedValueOnce(list(deleted, kept));
  await history.refresh();

  const receiptStarted = deferred<void>();
  const receipt = deferred<unknown>();
  request
    .mockRejectedValueOnce(new Error('Reply lost'))
    .mockImplementationOnce(() => {
      receiptStarted.resolve();
      return receipt.promise;
    })
    .mockResolvedValueOnce({ conversation: renamed });
  const removing = history.remove(deleted.id);
  await receiptStarted.promise;
  await history.rename(kept.id, renamed.title);
  receipt.resolve(list(kept));

  expect(await removing).toBe(true);
  expect(history.items).toEqual([renamed]);
  expect(request.mock.calls.filter(([, init]) => (init as RequestInit | undefined)?.method === 'DELETE')).toHaveLength(
    1,
  );
});

it('reports a refused deletion and ignores pending reads from a previous owner', async () => {
  const { request, history } = setup();
  const original = row('proof');
  const refused = new Error('Deletion refused');
  request.mockRejectedValueOnce(refused).mockResolvedValueOnce(list(original));
  await expect(history.remove(original.id)).rejects.toBe(refused);
  expect(history.items).toEqual([original]);

  const prior = deferred<unknown>();
  request.mockReturnValueOnce(prior.promise);
  const oldRead = history.refresh();
  history.clear();
  prior.resolve(list(original));
  expect(await oldRead).toBeUndefined();
  expect(history.items).toEqual([]);
  expect(history.loaded).toBe(false);
});
