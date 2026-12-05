import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash, randomBytes, randomUUID } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { webExplanationLimits } from '../apps/web/config';
import { shareSnapshot } from '../apps/web/share';
import type { WebExplanation } from '../apps/web/shared';
import { WebSharedProofs } from '../apps/web/sharedProofs';
import { WebStorage } from '../apps/web/storage';
import { readingDocument, readingEvidence, readingRun } from '../tests/helpers/shareReadingFixture';

const root = path.resolve(import.meta.dirname, '..');
const tmp = process.env.TMPDIR ?? '/data/lzh/default-storage/tmp';
const directory = fs.mkdtempSync(path.join(fs.existsSync(tmp) ? tmp : os.tmpdir(), 'web-shares-'));
const data = path.join(directory, 'data');
const tools = path.join(directory, 'bin');
const sha = (value: string) => createHash('sha256').update(value).digest('hex');
const storage = new WebStorage(data);
const session = () => {
  const id = randomBytes(32).toString('hex');
  const csrf = randomBytes(32).toString('hex');
  storage.saveSession({ id, csrf, touchedAt: Date.now() });
  return { id, headers: { Cookie: 'theoremos_session=' + id, 'X-CSRF-Token': csrf } };
};
const owner = session();
const other = session();
const run = readingRun();
const unreviewed = readingRun(randomUUID());
const interrupted = readingRun(randomUUID());
const creation = { schema: 'theorem-os.web-creation.v1' as const, requestId: 'shared-run', digest: sha('fixture') };
unreviewed.formalization = { id: randomUUID(), original: 'Fixture', confirmation: 'pending' };
storage.saveRun(owner.id, unreviewed);
storage.saveRun(owner.id, interrupted);
storage.saveRun(owner.id, run, creation);
const evidence = readingEvidence();
const document = readingDocument();
const explanationKey = sha(document.language + '\n' + document.target);
const explanation: WebExplanation = {
  id: randomUUID(),
  runId: run.id,
  target: document.target,
  language: document.language,
  status: 'approved',
  model: 'fixture-private-writer',
  effort: 'high',
  maxRunSeconds: webExplanationLimits.maxRunSeconds,
  maxTotalTokens: webExplanationLimits.maxTotalTokens,
  createdAt: new Date().toISOString(),
  updatedAt: new Date().toISOString(),
};
storage.saveExplanation(owner.id, explanationKey, explanation);
storage.saveExplanationEvidence(owner.id, run.id, explanationKey, evidence);
const unboundExplanation = { ...explanation, language: 'en' as const };
const unboundKey = sha(unboundExplanation.language + '\n' + document.target);
storage.saveExplanation(owner.id, unboundKey, unboundExplanation);
storage.saveExplanationEvidence(owner.id, run.id, unboundKey, evidence);

const reservation = net.createServer();
reservation.listen(0, '127.0.0.1');
await once(reservation, 'listening');
const port = (reservation.address() as net.AddressInfo).port;
await new Promise<void>(resolve => reservation.close(() => resolve()));
const base = 'http://127.0.0.1:' + port;
fs.mkdirSync(tools);
fs.symlinkSync(process.execPath, path.join(tools, 'bun'));
function start() {
  const child = spawn(path.join(root, 'target/release/theoremos-web'), ['--compatibility'], {
    cwd: root,
    env: {
      PATH: tools,
      TMPDIR: directory,
      THEOREMOS_WEB_DATA_ROOT: data,
      THEOREMOS_WEB_STATIC_ROOT: directory,
      THEOREMOS_WEB_PUBLIC_URL: base,
      THEOREMOS_WEB_PORT: String(port),
      THEOREMOS_WEB_AUTH: 'none',
      THEOREMOS_WEB_STATIC_ADDON: path.join(root, 'target/release/libtheoremos_web.so'),
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const closed = once(child, 'close');
  let output = '';
  child.stderr.on('data', chunk => (output += chunk));
  child.stdout.on('data', chunk => (output += chunk));
  return {
    get output() {
      return output;
    },
    async ready() {
      const timeout = Date.now() + 10_000;
      while (Date.now() < timeout && child.exitCode === null) {
        if ((await send('/healthz').catch(() => undefined))?.ok) return;
        await delay(20);
      }
      assert.fail('Web listener did not become ready: ' + output);
    },
    async close() {
      child.kill('SIGTERM');
      await closed;
    },
  };
}
const endpoint = '/api/runs/' + run.id;
const interruptedEndpoint = '/api/runs/' + interrupted.id;
const url = endpoint + '/share';
const send = (route: string, opts?: RequestInit) =>
  fetch(base + route, { ...opts, signal: AbortSignal.timeout(5_000) });
const write = (method: string, headers = owner.headers, route = url) => send(route, { method, headers });
const published = (token: string) => send('/api/share/' + token);
let server = start();

try {
  await server.ready();
  const socketDir = fs.readdirSync(directory).find(name => name.startsWith('theoremos-web-'));
  assert.ok(socketDir, server.output);
  const socket = path.join(directory, socketDir, 'backend.sock');
  let interruptedToken: string;
  fs.renameSync(socket, socket + '.paused');
  try {
    const own = await send(url, { headers: owner.headers });
    assert.equal(own.status, 200, await own.clone().text());
    assert.deepEqual(await own.json(), { share: null });
    assert.equal((await write('POST', other.headers)).status, 404);
    assert.equal((await write('POST', { ...owner.headers, 'X-CSRF-Token': 'wrong' })).status, 403);
    assert.equal((await write('POST', owner.headers, '/api/runs/' + unreviewed.id + '/share')).status, 409);

    const concurrent = await Promise.all([write('POST'), write('POST')]);
    assert.deepEqual(concurrent.map(response => response.status).sort(), [200, 201], server.output);
    const [{ share }, { share: replay }] = await Promise.all(concurrent.map(response => response.json()));
    assert.deepEqual(share, replay);
    assert.equal(share.url, base + '/share.html#' + share.token);
    const publicResponse = await published(share.token);
    assert.equal(publicResponse.status, 200);
    assert.equal(publicResponse.headers.get('set-cookie'), null);
    const body = await publicResponse.json();
    assert.deepEqual(
      body.share,
      shareSnapshot(storage.getRun(owner.id, run.id)!, share.createdAt, undefined, {
        explanations: [document],
      }),
    );
    const visible = JSON.stringify(body.share);
    for (const value of ['PRIVATE-DIAGNOSTIC', 'PRIVATE-CHECK-LOG', 'fixture-private-writer', run.id, 'providerId'])
      assert.ok(!visible.includes(value), value);

    const shares = '/api/research/shared-proofs';
    const lookup = shares + '?tokenDigest=' + sha(share.token);
    const writeReading = (route: string, body: unknown, headers = other.headers) =>
      send(route, {
        method: 'POST',
        headers: { ...headers, 'content-type': 'application/json' },
        body: JSON.stringify(body),
      });
    const item = async (response: Response, status = 200) => {
      assert.equal(response.status, status, await response.clone().text());
      return (await response.json()).item;
    };
    assert.deepEqual(await (await send(lookup, { headers: other.headers })).json(), {});
    const registration = { requestId: 'recipient', token: share.token };
    const reading = await item(await writeReading(shares, registration), 201);
    const legacy = new WebSharedProofs(storage);
    assert.deepEqual(reading, legacy.register(other.id, registration));
    assert.equal((await send(shares + '/' + reading.id, { headers: owner.headers })).status, 404);
    assert.deepEqual(await item(await send(lookup, { headers: other.headers })), {
      id: reading.id,
      digest: reading.digest,
    });
    assert.ok(!JSON.stringify(reading).includes(share.token));
    const prepare = shares + '/' + reading.id + '/prepare';
    const confirmation = { requestId: 'prepare-original', expectedDigest: reading.digest, confirmed: true };
    assert.equal((await writeReading(prepare, { ...confirmation, confirmed: false })).status, 400);
    assert.equal((await writeReading(prepare, { ...confirmation, expectedDigest: '0'.repeat(64) })).status, 409);
    const prepared = await item(await writeReading(prepare, confirmation), 201);
    assert.deepEqual(prepared, legacy.prepared(other.id, prepared.id));
    assert.equal(prepared.source, body.share.source);
    assert.ok(!('proof' in prepared));

    const collections = '/api/research/collections';
    const collection = await item(
      await writeReading(collections, { requestId: 'create-share-bookmarks', title: 'Reading notes' }),
      201,
    );
    const collectionUrl = collections + '/' + collection.id;
    const bookmarked = await item(
      await writeReading(collectionUrl + '/items', {
        requestId: 'save-reading-notes',
        expectedRevision: collection.revision,
        target: { kind: 'share', shareId: reading.id },
        note: 'Private fixture note',
      }),
    );
    assert.equal(bookmarked.items[0].available, true);
    assert.equal(bookmarked.items[0].href, 'share.html?reading=' + reading.id);
    assert.equal((await send(collectionUrl, { headers: owner.headers })).status, 404);

    fs.unlinkSync(path.join(data, 'shares', sha(share.token) + '.json'));
    assert.equal((await published(share.token)).status, 404);
    const recovered = await write('POST');
    assert.equal(recovered.status, 200);
    assert.deepEqual(await recovered.json(), { share });
    assert.equal((await published(share.token)).status, 200);

    assert.equal((await write('DELETE', other.headers)).status, 404);
    assert.equal((await write('DELETE')).status, 200);
    assert.equal((await published(share.token)).status, 404);
    assert.equal((await send(lookup, { headers: other.headers })).status, 404);
    assert.equal((await writeReading(prepare, { ...confirmation, requestId: 'after-revocation' })).status, 404);
    assert.deepEqual(await item(await writeReading(prepare, confirmation), 201), prepared);
    assert.deepEqual(
      await item(await send(shares + '/preparations/' + prepared.id, { headers: other.headers })),
      prepared,
    );
    const revoked = await item(await send(collectionUrl, { headers: other.headers }));
    assert.equal(revoked.items[0].available, false);
    assert.equal(revoked.items[0].note, 'Private fixture note');
    assert.ok(!('href' in revoked.items[0]));
    assert.equal((await write('DELETE')).status, 200);

    const listed = await send('/api/runs', { headers: owner.headers });
    assert.equal(listed.status, 200);
    assert.ok((await listed.json()).runs.some((row: { id: string }) => row.id === run.id));
    assert.equal((await write('DELETE', other.headers, endpoint)).status, 404);
    assert.equal((await write('DELETE', { ...owner.headers, 'X-CSRF-Token': 'wrong' }, endpoint)).status, 403);
    storage.saveRun(owner.id, { ...unreviewed, status: 'running' });
    assert.equal((await write('DELETE', owner.headers, '/api/runs/' + unreviewed.id)).status, 409);
    storage.saveRun(owner.id, unreviewed);

    const [create, remove] = await Promise.all([write('POST'), write('DELETE', owner.headers, endpoint)]);
    assert.ok([201, 404].includes(create.status), await create.clone().text());
    assert.equal(remove.status, 200, await remove.clone().text());
    assert.deepEqual(await remove.json(), { deletedId: run.id });
    if (create.status === 201) assert.equal((await published((await create.json()).share.token)).status, 404);
    assert.equal((await write('POST')).status, 404);
    assert.deepEqual(storage.deletedCreation(owner.id, creation.requestId), creation);
    assert.deepEqual(fs.readdirSync(path.join(data, 'shares')), []);
    const updated = await send('/api/runs', {
      headers: { ...owner.headers, 'If-None-Match': listed.headers.get('etag')! },
    });
    assert.equal(updated.status, 200);
    assert.ok(!(await updated.json()).runs.some((row: { id: string }) => row.id === run.id));

    const interruptedShare = await write('POST', owner.headers, interruptedEndpoint + '/share');
    assert.equal(interruptedShare.status, 201, await interruptedShare.clone().text());
    interruptedToken = (await interruptedShare.json()).share.token;
    const index = path.join(data, 'shares', sha(interruptedToken) + '.json');
    const indexData = fs.readFileSync(index);
    fs.unlinkSync(index);
    fs.mkdirSync(index);
    // Make share-index removal fail after the run directory has already moved.
    const failed = await write('DELETE', owner.headers, interruptedEndpoint);
    assert.equal(failed.status, 500, await failed.clone().text());
    assert.equal((await send(interruptedEndpoint, { headers: owner.headers })).status, 404);
    const afterFailure = await send('/api/runs', { headers: owner.headers });
    assert.ok(!(await afterFailure.json()).runs.some((row: { id: string }) => row.id === interrupted.id));
    fs.rmdirSync(index);
    fs.writeFileSync(index, indexData);
    assert.equal((await published(interruptedToken)).status, 404);
  } finally {
    fs.renameSync(socket + '.paused', socket);
  }

  const retired = path.join(data, 'owners', sha(owner.id), 'retired-runs', interrupted.id);
  assert.ok(fs.existsSync(retired));
  await server.close();
  server = start();
  await server.ready();
  assert.ok(!fs.existsSync(retired));
  assert.ok(!fs.existsSync(path.join(data, 'shares', sha(interruptedToken) + '.json')));
  assert.equal((await published(interruptedToken)).status, 404);
  console.log(
    'Rust shares and terminal run deletion work without the backend socket and recover an interrupted cleanup.',
  );
} finally {
  await server.close();
  fs.rmSync(directory, { recursive: true, force: true });
}
