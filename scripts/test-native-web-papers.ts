import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash, randomBytes, randomUUID } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import http from 'node:http';
import { createServer } from 'node:https';
import net from 'node:net';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { WebKeyVault } from '../apps/web/keyVault';
import type { WebPaperDraftJob, WebPaperOverview } from '../apps/web/paperTypes';
import type { WebRun } from '../apps/web/shared';
import { WebStorage } from '../apps/web/storage';
import { zip } from '../apps/web/verificationKit';
import { paperTemplate } from '../src/math/paperDraft';
import { nativeTlsFixture } from '../tests/helpers/nativeTlsFixture';

const root = path.resolve(import.meta.dirname, '..');
const temp = process.env.TMPDIR ?? '/data/lzh/default-storage/tmp';
const directory = fs.mkdtempSync(path.join(fs.existsSync(temp) ? temp : '/var/tmp', 'web-papers-'));
const data = path.join(directory, 'data');
const bin = path.join(directory, 'bin');
fs.mkdirSync(bin);
const sha = (value: string) => createHash('sha256').update(value).digest('hex');
const vaultKey = randomBytes(32);
const savedKey = 'disposable-saved-paper-key';
const userKey = 'disposable-explicit-paper-key';
const serverKey = 'disposable-server-paper-key';
const target = 'Fixture.identity';
const source = 'namespace Fixture\ntheorem identity (n : Nat) : n = n := by sorry\nend Fixture\n';
const proof = source
  .replace('by sorry', 'by rfl')
  .replace('theorem identity', 'lemma extra : True := trivial\ntheorem identity');
const oldMain = '\\begin{theorem}\nThe saved draft.\n\\end{theorem}\n';
const first =
  '\\begin{theorem}\nFor every $n\\in\\mathbb{N}$, $n=n$.\n\\end{theorem}\n\\begin{proof}\nImmediate.\n\\end{proof}';
const revised = first.replace('Immediate.', 'Reflexivity of equality proves the claim.');
const fakePdf = Buffer.from('%PDF-1.7 fixture paper\n');
const model = 'fixture-paper/model';
const findings = [{ line: 5, message: 'Name the reason for equality.' }];

type Call = {
  key: string | undefined;
  url: string | undefined;
  body: {
    model: string;
    reasoning?: { effort: string };
    input: { content: string; role: string }[];
    store: boolean;
    stream: boolean;
  };
};
const calls: Call[] = [];
let upstreamError: unknown;
let releaseFirst!: () => void;
const firstReply = new Promise<void>(resolve => {
  releaseFirst = resolve;
});
const tls = nativeTlsFixture(directory);
const gateway = createServer({ cert: fs.readFileSync(tls.cert), key: fs.readFileSync(tls.key) }, async (req, res) => {
  try {
    assert.equal(req.method, 'POST');
    assert.equal(req.url, '/paper/v1/responses');
    const chunks: Buffer[] = [];
    for await (const chunk of req) chunks.push(chunk);
    const body: Call['body'] = JSON.parse(Buffer.concat(chunks).toString('utf8'));
    calls.push({ url: req.url, key: req.headers.authorization, body });
    const index = calls.length - 1;
    const answer = [first, JSON.stringify({ findings }), revised, '{"findings":[]}', revised, '{"findings":[]}'][index];
    assert(answer, 'Unexpected extra Responses call');
    if (index === 0) await firstReply;
    res.writeHead(200, { 'Content-Type': 'text/event-stream' });
    res.end(
      'data: ' +
        JSON.stringify({ type: 'response.output_text.delta', delta: answer }) +
        '\n\n' +
        'data: ' +
        JSON.stringify({ type: 'response.completed', response: { status: 'completed' } }) +
        '\n\n',
    );
  } catch (error) {
    upstreamError = error;
    res.writeHead(500).end();
  }
});
gateway.listen(0, '127.0.0.1');
await once(gateway, 'listening');
const peer = gateway.address() as net.AddressInfo;
const paperUrl = 'https://127.0.0.1:' + peer.port + '/paper/v1';
const providers = [
  { id: 'sub2api', name: 'Fixture research', baseUrl: 'https://127.0.0.1:' + peer.port + '/research/v1' },
  { id: 'fixture', name: 'Fixture paper', baseUrl: paperUrl },
];

const storage = new WebStorage(data);
const accounts = ['admin@example.org', 'reviewer@example.org'].map(email => {
  const account = { id: randomUUID(), email };
  const session = {
    id: randomBytes(32).toString('hex'),
    csrf: randomBytes(32).toString('hex'),
    touchedAt: Date.now(),
    account,
  };
  storage.saveRecord(['accounts', sha(email) + '.json'], { ...account, createdAt: new Date().toISOString() });
  storage.saveSession(session);
  return {
    account,
    owner: 'account:' + account.id,
    headers: {
      Cookie: 'theoremos_session=' + session.id,
      'X-CSRF-Token': session.csrf,
      'Content-Type': 'application/json',
    },
  };
});
const [owner, other] = accounts;
const at = new Date().toISOString();
const id = randomUUID();
const pending = randomUUID();
const run: WebRun = {
  id,
  title: 'Accepted Lean fixture',
  createdAt: at,
  updatedAt: at,
  finishedAt: at,
  status: 'completed',
  phase: 'finished',
  providerId: 'sub2api',
  model: 'fixture-research-model',
  effort: 'max',
  environment: 'standard',
  source,
  task: 'Verify the fixture target.',
  maxTurns: 0,
  maxRunSeconds: 0,
  maxTotalTokens: 0,
  workers: 1,
  coordination: 'independent',
  events: [],
  result: {
    status: 'evaluated_passed',
    proof,
    report: {
      evaluator: {
        verification: {
          verification: { results: [{ theoremName: target, elaboratedDeclarationType: '∀ n : Nat, n = n' }] },
        },
      },
    },
  },
};
storage.saveRun(owner!.owner, run);
storage.saveRun(owner!.owner, { ...run, id: pending, result: { ...run.result!, status: 'evaluated_failed' } });
const key = (language: 'en' | 'zh') => sha(JSON.stringify([target, language]));
const seeded: WebPaperDraftJob = {
  id: randomUUID(),
  runId: id,
  target,
  language: 'en',
  leanSha256: sha(proof),
  templateVersion: paperTemplate.version,
  createdAt: at,
  status: 'done',
  providerId: 'fixture',
  model,
  draft: {
    main: oldMain,
    template: paperTemplate.source,
    templateVersion: paperTemplate.version,
    findings: [],
    review: 'pending',
  },
};
storage.savePaperDraft(owner!.owner, id, key('en'), seeded);
storage.savePaperDraft(owner!.owner, id, key('zh'), {
  ...seeded,
  id: randomUUID(),
  language: 'zh',
  leanSha256: sha(source),
});
new WebKeyVault(vaultKey, storage).save(owner!.account.id, 'fixture', paperUrl, savedKey);
fs.symlinkSync(process.execPath, path.join(bin, 'bun'));
fs.writeFileSync(
  path.join(bin, 'docker'),
  [
    '#!' + process.execPath,
    'const args = process.argv.slice(2);',
    'if (args[0] === "image") console.log("v1|v1|v1||v1|sha256:" + "a".repeat(64));',
    'else if (args[0] === "create") {',
    '  if (!["--network=none", "--read-only", "10001:10001", "offline-tex"].every(flag => args.includes(flag))',
    '      || !args.at(-1).includes("-no-shell-escape")) process.exit(2);',
    '} else if (args[0] === "start") {',
    '  const {main,template} = JSON.parse(await Bun.stdin.text());',
    '  if (!main || !template.includes("\\\\documentclass")) process.exit(3);',
    '  console.log(JSON.stringify({ok:true,pdf:' + JSON.stringify(fakePdf.toString('base64')) + '}));',
    '} else if (args[0] !== "rm") process.exit(1);',
    '',
  ].join('\n'),
  { mode: 0o700 },
);

async function listen() {
  const reservation = net.createServer();
  reservation.listen(0, '127.0.0.1');
  await once(reservation, 'listening');
  const port = (reservation.address() as net.AddressInfo).port;
  await new Promise<void>(resolve => reservation.close(() => resolve()));
  const base = 'http://127.0.0.1:' + port;
  const child = spawn(path.join(root, 'target/release/theoremos-web'), ['--compatibility'], {
    cwd: root,
    env: {
      PATH: bin,
      TMPDIR: directory,
      SSL_CERT_FILE: tls.ca,
      NODE_EXTRA_CA_CERTS: tls.ca,
      THEOREMOS_WEB_DATA_ROOT: data,
      THEOREMOS_WEB_STATIC_ROOT: directory,
      THEOREMOS_WEB_PUBLIC_URL: base,
      THEOREMOS_WEB_PORT: String(port),
      THEOREMOS_WEB_AUTH: 'email',
      THEOREMOS_WEB_SMTP_URL: 'log:',
      THEOREMOS_WEB_MAIL_FROM: 'TheoremOS <mail@example.org>',
      THEOREMOS_WEB_ALLOWLIST: accounts.map(user => user.account.email).join(','),
      THEOREMOS_WEB_ADMINS: owner!.account.email,
      THEOREMOS_WEB_KEY_SECRET: vaultKey.toString('hex'),
      THEOREMOS_WEB_ADMIN_KEYS: JSON.stringify({ sub2api: serverKey, fixture: serverKey }),
      THEOREMOS_WEB_PROVIDERS: JSON.stringify(providers),
      THEOREMOS_WEB_TEX_IMAGE: 'offline-tex',
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const closed = once(child, 'close');
  let log = '';
  child.stderr.on('data', chunk => (log += chunk));
  child.stdout.on('data', chunk => (log += chunk));
  const stop = async () => {
    child.kill();
    await closed;
  };
  const request = (uri: string, options?: RequestInit) =>
    fetch(base + uri, { headers: owner!.headers, ...options, signal: AbortSignal.timeout(8_000) });
  async function until<T>(check: () => Promise<T | undefined>) {
    const deadline = Date.now() + 10_000;
    while (Date.now() < deadline && child.exitCode === null) {
      const value = await check();
      if (value !== undefined) return value;
      await delay(25);
    }
    throw new Error('Paper fixture did not reach its expected state\n' + log);
  }
  try {
    await until(async () => (await request('/healthz').catch(() => undefined))?.ok || undefined);
    const socket = path.join(
      directory,
      fs.readdirSync(directory).find(name => name.startsWith('theoremos-web-'))!,
      'backend.sock',
    );
    async function withoutBackend<T>(operation: () => Promise<T>) {
      fs.renameSync(socket, socket + '.paused');
      try {
        return await operation();
      } finally {
        fs.renameSync(socket + '.paused', socket);
      }
    }
    async function withBackend<T>(operation: () => Promise<T>) {
      fs.renameSync(socket + '.paused', socket);
      try {
        return await operation();
      } finally {
        fs.renameSync(socket, socket + '.paused');
      }
    }
    function legacy(uri: string) {
      return new Promise<{ status: number; body: unknown }>((resolve, reject) => {
        const req = http.get(
          { socketPath: socket, path: uri, headers: { ...owner!.headers, Host: new URL(base).host } },
          res => {
            let text = '';
            res.on('data', chunk => (text += chunk));
            res.on('end', () => {
              try {
                resolve({ status: res.statusCode!, body: JSON.parse(text) });
              } catch (error) {
                reject(error);
              }
            });
          },
        );
        req.on('error', reject);
      });
    }
    return { request, legacy, withoutBackend, withBackend, until, stop };
  } catch (error) {
    await stop();
    throw error;
  }
}

const runRoute = '/api/runs/' + id;
const paperRoute = runRoute + '/paper';
const read = async (response: Response) => ({ status: response.status, body: await response.json() });
const zipDate = (bytes: Buffer) => {
  const time = bytes.readUInt16LE(10),
    day = bytes.readUInt16LE(12);
  return new Date(
    1980 + (day >>> 9),
    ((day >>> 5) & 15) - 1,
    day & 31,
    time >>> 11,
    (time >>> 5) & 63,
    (time & 31) * 2,
  );
};
try {
  const app = await listen();
  try {
    const original = await app.legacy(paperRoute);
    const stale = await app.legacy(paperRoute + '?language=zh');
    assert.equal(original.status, 200);
    assert.equal(stale.status, 200);
    const overview = original.body as WebPaperOverview;
    assert.equal(overview.target, target);
    assert.equal(overview.defaultProviderId, 'fixture');
    assert.deepEqual(
      overview.providers.map(provider => [provider.id, provider.defaultModel, provider.key]),
      [
        ['sub2api', run.model, 'server'],
        ['fixture', model, 'saved'],
      ],
    );
    assert.deepEqual(overview.job, seeded);
    assert.equal((stale.body as WebPaperOverview).job, undefined);
    await app.withoutBackend(async () => {
      assert.deepEqual(await read(await app.request(paperRoute)), original);
      assert.deepEqual(await read(await app.request(paperRoute + '?language=zh')), stale);
      assert.equal((await app.request(paperRoute, { headers: other!.headers })).status, 404);
      assert.equal((await app.request(paperRoute, { headers: {} })).status, 401);
      assert.equal((await app.request(paperRoute + '?target=Fixture.extra')).status, 400);
      assert.equal((await app.request('/api/runs/' + pending + '/paper')).status, 409);
      assert.equal((await app.request(paperRoute + '/pdf?language=zh')).status, 404);
      const post = (body: object, headers = owner!.headers) =>
        app.request(paperRoute, { method: 'POST', headers, body: JSON.stringify(body) });
      assert.equal((await post({}, { ...owner!.headers, 'X-CSRF-Token': 'wrong' })).status, 403);
      const started = await read(await post({}));
      assert.equal(started.status, 202, JSON.stringify(started.body));
      assert.deepEqual(started.body.job.draft, seeded.draft);
      await app.until(async () => calls.length === 1 || undefined);
      assert.equal(calls[0]?.key, 'Bearer ' + savedKey);
      // The job dispatcher asks the Rust paper queue before deleting a run.
      await app.withBackend(async () => {
        const deletion = await app.request(runRoute, { method: 'DELETE' });
        assert.equal(deletion.status, 409, await deletion.text());
      });
      const duplicate = await read(await post({}));
      assert.equal(duplicate.status, 202);
      assert.equal(duplicate.body.job.id, started.body.job.id);
      assert.equal((await post({ language: 'zh' })).status, 429);
      releaseFirst();
      const done = async (jobId: string) =>
        app.until(async () => {
          if (upstreamError) throw upstreamError;
          const { body } = await read(await app.request(paperRoute));
          const job = body.job as WebPaperDraftJob | undefined;
          assert(job?.status !== 'error', JSON.stringify(job));
          return job?.id === jobId && job.status === 'done' ? job : undefined;
        });
      const job = await done(started.body.job.id);
      assert.deepEqual(job.draft, { ...seeded.draft!, main: revised + '\n', review: 'reviewed' });
      assert.equal(calls.length, 4);
      assert.deepEqual(
        calls.map(call => call.body.model),
        Array(4).fill(model),
      );
      for (const { body } of calls) {
        assert.equal(body.store, false);
        assert.equal(body.stream, true);
        assert.equal(body.reasoning, undefined);
        const material = JSON.parse(body.input[0]!.content);
        assert.equal(material.target, target);
        assert.equal(material.statement, '∀ n : Nat, n = n');
        assert.equal(material.proof, proof);
      }
      const retry = await read(await post({ apiKey: userKey }));
      assert.equal(retry.status, 202);
      const completed = await done(retry.body.job.id);
      assert.equal(calls.length, 6);
      assert(calls.slice(4).every(call => call.key === 'Bearer ' + userKey));
      assert(!JSON.stringify(completed).includes(userKey) && !JSON.stringify(completed).includes(savedKey));
      const zipResponse = await app.request(paperRoute + '/download');
      assert.equal(zipResponse.status, 200);
      assert.equal(zipResponse.headers.get('content-type'), 'application/zip');
      const archive = Buffer.from(await zipResponse.arrayBuffer());
      assert.deepEqual(
        archive,
        zip(
          [
            { name: 'template.tex', content: paperTemplate.source },
            { name: 'main.tex', content: revised + '\n' },
          ],
          zipDate(archive),
        ),
      );
      const pdf = await app.request(paperRoute + '/pdf');
      assert.equal(pdf.status, 200, pdf.status === 200 ? undefined : await pdf.text());
      assert.equal(pdf.headers.get('content-type'), 'application/pdf');
      assert.equal(
        pdf.headers.get('content-disposition'),
        'attachment; filename="paper-' + id.slice(0, 8) + '-en.pdf"',
      );
      assert.deepEqual(Buffer.from(await pdf.arrayBuffer()), fakePdf);
    });
  } finally {
    releaseFirst();
    await app.stop();
  }
  const checkpoint = storage.getPaperDraft(owner!.owner, id, key('en'))!;
  assert.equal(checkpoint.status, 'done');
  storage.savePaperDraft(owner!.owner, id, key('en'), { ...checkpoint, status: 'revising' });
  const restored = await listen();
  try {
    await restored.withoutBackend(async () => {
      const response = await read(await restored.request(paperRoute));
      assert.equal(response.status, 200);
      assert.deepEqual(response.body.job, { ...checkpoint, status: 'error', error: 'interrupted' });
      assert.equal((await restored.request(paperRoute + '/download')).status, 200);
    });
  } finally {
    await restored.stop();
  }
  console.log(
    'Rust paper HTTP matched saved drafts and permissions, generated and revised through local Responses, and recovered downloads after restart.',
  );
} finally {
  gateway.closeAllConnections();
  gateway.close();
  fs.rmSync(directory, { recursive: true, force: true });
}
