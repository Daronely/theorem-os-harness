import { expect, it } from 'bun:test';
import { createHash } from 'node:crypto';
import { SubmissionIdentity, setSubmissionIdentityRuntime } from '../apps/web/client/submissionIdentity';

const moduleUrl = new URL('../out/web/browser/workbench.js', import.meta.url);
const native = await import(moduleUrl.href);
native.initSync({ module: await Bun.file(new URL('workbench_bg.wasm', moduleUrl)).bytes() });
setSubmissionIdentityRuntime(native);

const hash = (json: string) => createHash('sha256').update(json).digest('hex');

function fixture() {
  return {
    saved: null as string | null,
    getItem() {
      return this.saved;
    },
    setItem(_key: string, item: string) {
      this.saved = item;
    },
    removeItem() {
      this.saved = null;
    },
  };
}

it('uses the original JavaScript digest for saved requests with numeric keys, Unicode keys and nested arrays', async () => {
  const storage = fixture();
  const metadata = {
    '\uE000': true,
    9: null,
    '𝕏': [{ z: undefined, b: 1e-7, a: -0 }],
    2: 'first',
    ['__proto__']: 'ordinary key',
  };
  const input = { task: 'typed α', metadata, apiKey: 'fixture secret', requestId: 'ignored', saveKey: true };
  const id = await new SubmissionIdentity(storage).prepare(input);
  const canonical =
    '{"metadata":{"2":"first","9":null,"__proto__":"ordinary key","𝕏":[{"a":0,"b":1e-7}],"\uE000":true},"task":"typed α"}';
  expect(JSON.parse(storage.saved!)).toEqual({ requestId: id, digest: hash(canonical) });
  expect(await new SubmissionIdentity(storage).prepare({ ...input, apiKey: 'changed' })).toBe(id);

  const legacyId = crypto.randomUUID();
  storage.saved = JSON.stringify({ requestId: legacyId, digest: hash(JSON.stringify({ task: input.task, metadata })) });
  expect(await new SubmissionIdentity(storage).prepare(input)).toBe(legacyId);
  expect(JSON.parse(storage.saved!)).toEqual({ requestId: legacyId, digest: hash(canonical) });
});

it('clearing on the same turn cancels an in-flight prepare and leaves a newer request intact', async () => {
  const storage = fixture();
  const identity = new SubmissionIdentity(storage);
  const stale = identity.prepare({ task: 'old draft', apiKey: '' }).catch(error => error);
  identity.clear();
  const next = await identity.prepare({ task: 'new draft', apiKey: '' });
  expect(await stale).toEqual(new Error('Submission identity changed'));
  expect(JSON.parse(storage.saved!).requestId).toBe(next);
});
