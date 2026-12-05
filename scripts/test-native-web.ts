// Builds are separate so this exercises the exact executable and addon shipped in the web image.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { chromium } from 'playwright';
import { canonicalMathJson } from '../src/math/mathRuntimeIo';
import { WebAuth } from '../apps/web/auth';
import { WebKnowledgeService } from '../apps/web/knowledgeService';
import { freezeModuleConfiguration } from '../apps/web/moduleRegistry';
import { standaloneObservationFrame } from '../apps/web/observationSources';
import { WebStorage } from '../apps/web/storage';
import { WebKeyVault } from '../apps/web/keyVault';
import { verificationKit } from '../apps/web/verificationKit';
import type { WebExplanationOverview, WebRun } from '../apps/web/shared';
import { workbenchReturn } from '../apps/web/shared';
import { buildTheoremKnowledge } from '../src/solver/theoremKnowledge';
import { readingRun } from '../tests/helpers/shareReadingFixture';
import { webExplanationEvidence } from '../tests/helpers/webExplanationFixture';
import { verifyExplanationEvidence } from '../apps/web/explanation';

const checkout = path.resolve(import.meta.dirname, '..');
const binary = path.join(checkout, 'target/release/theoremos-web');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'web-http-'));
const tools = path.join(dir, 'bin'),
  assets = path.join(dir, 'site'),
  data = path.join(dir, 'data');
const browserMode = process.argv.includes('--browser');
const file = (name: string, contents: string) => {
  fs.mkdirSync(path.dirname(name), { recursive: true });
  fs.writeFileSync(name, contents);
};
const digest = (s: string) => createHash('sha256').update(s).digest('hex');
const backendSocket = () =>
  path.join(
    dir,
    fs.readdirSync(dir).find(name => name.startsWith('theoremos-web-'))!,
    'backend.sock',
  );
async function withoutBackend<T>(exercise: () => Promise<T>) {
  const socket = backendSocket();
  fs.renameSync(socket, socket + '.paused');
  try {
    return await exercise();
  } finally {
    fs.renameSync(socket + '.paused', socket);
  }
}
async function legacyRead(
  base: string,
  route: string,
  headers: Record<string, string> = {},
  post?: string,
  socket = backendSocket(),
) {
  return new Promise<{ status: number; body: unknown }>((resolve, reject) => {
    const req = http.request(
      {
        socketPath: socket,
        path: route,
        method: post === undefined ? 'GET' : 'POST',
        headers: { host: new URL(base).host, ...headers },
      },
      res => {
        let text = '';
        res.on('data', chunk => (text += chunk));
        res.on('end', () => {
          try {
            resolve({ status: res.statusCode!, body: JSON.parse(text) });
          } catch (e) {
            reject(e);
          }
        });
      },
    );
    req.on('error', reject);
    req.end(post);
  });
}
async function result(base: string, route: string, headers: Record<string, string> = {}) {
  const res = await fetch(base + route, { headers });
  return { status: res.status, body: await res.json() };
}
// Compare every ZIP byte, including timestamps, file order, modes and CRCs.
async function compareProofDownload(base: string, route: string, headers: Record<string, string>) {
  const record = (await legacyRead(base, route, headers)).body as { run: WebRun };
  await withoutBackend(async () => {
    const response = await fetch(base + route + '/verification-kit', { headers });
    assert.equal(response.status, 200);
    const zip = Buffer.from(await response.arrayBuffer());
    const time = zip.readUInt16LE(10),
      day = zip.readUInt16LE(12);
    const timestamp = new Date(
      1980 + (day >>> 9),
      ((day >>> 5) & 15) - 1,
      day & 31,
      time >>> 11,
      (time >>> 5) & 63,
      (time & 31) * 2,
    );
    const expected = verificationKit(record.run, timestamp)!;
    assert.equal(response.headers.get('content-type'), 'application/zip');
    assert.equal(response.headers.get('content-length'), String(expected.content.length));
    assert.equal(response.headers.get('content-disposition'), `attachment; filename="${expected.filename}"`);
    assert.equal(response.headers.get('cache-control'), 'no-store');
    assert.ok(zip.equals(expected.content), 'ZIP bytes differ from the workbench export');
  });
}
function installChecker() {
  const docker = path.join(tools, 'docker');
  file(
    docker,
    `#!${process.execPath}
const action = process.argv[2];
const fs = await import('node:fs');
const jobs = process.env.TMPDIR + '/jobs-mode';
const explanations = process.env.TMPDIR + '/explanations-mode';
const captureFile = name => {
  const prefix = 'theoremos-web-';
  if (name?.startsWith(prefix)) return jobs + '.' + name.slice(prefix.length) + '.capture';
};
if ((fs.existsSync(jobs) || fs.existsSync(explanations)) && action === 'image') {
  console.log('v1|v1|v1||v1|sha256:'+ 'a'.repeat(64));
} else if (fs.existsSync(explanations) && action === 'create' && process.argv.at(-1) === 'explain') {
  if (!process.argv.includes('--read-only')) process.exit(2);
} else if (fs.existsSync(jobs) && action === 'create' && process.argv.includes('--pids-limit=256') && !process.argv.includes('--network=none')){
  if (!process.argv.includes('--read-only')) process.exit(2);
} else if (action === 'create') {
  if (!process.argv.includes('--network=none') || !process.argv.includes('--read-only')) process.exit(2);
} else if (action === 'start') {
  const input = await Bun.stdin.text();
  const name = process.argv.at(-1);
  if (name.startsWith('theoremos-check-') && !input.startsWith('{')) {
    fs.appendFileSync(process.env.TMPDIR + '/editor-checks', name + '\\n');
    if (input.includes('holdEditorCheck')) {
      fs.writeFileSync(process.env.TMPDIR + '/editor-check-started', name);
      await Bun.sleep(60_000);
    }
    if (input.includes('badEditorCheck')) {
      console.log(JSON.stringify({severity:'error',data:'unknown identifier',pos:{line:1,column:34},endPos:{line:1,column:41}}));
      process.exit(1);
    }
    if (input.includes('by sorry')) {
      console.log(JSON.stringify({severity:'warning',kind:'hasSorry',data:'declaration uses sorry',pos:{line:1,column:0}}));
    }
    process.exit(0);
  }
  const packet = JSON.parse(input);
  if (name.startsWith('theoremos-check-') && packet.sourceFile === 'Submission.lean' && !packet.query) {
    const prefix = 'Submission/Library/TheoremOS/BooleanCube/';
    const names = packet.modules.map(module => module.file);
    const dependency = names.indexOf(prefix + 'Fourier.lean');
    const selected = names.indexOf(prefix + 'Influence.lean');
    if (dependency === -1 || selected <= dependency ||
        !packet.modules.every(module => module.source.length > 0) ||
        !packet.source.startsWith('import Submission.Library.TheoremOS.BooleanCube.Influence\\n')) process.exit(2);
    process.exit(0);
  }
  if (fs.existsSync(explanations) && typeof packet.proof === 'string') {
    const attempt = explanations + '.' + packet.id;
    fs.writeFileSync(attempt + '.started', new Bun.CryptoHasher('sha256').update(packet.apiKey).digest('hex'));
    console.log(JSON.stringify({type:'progress',progress:{phase:'writing',batches:2,round:1,tokens:19}}));
    while (fs.existsSync(explanations) && !fs.existsSync(attempt + '.result')) await Bun.sleep(20);
    if (fs.existsSync(attempt + '.result')) console.log(fs.readFileSync(attempt + '.result', 'utf8'));
    process.exit(0);
  }
  if (fs.existsSync(jobs) && packet.input && typeof packet.id === 'string') {
    const attempt = jobs + '.' + packet.id;
    const parentStatus = fs.readFileSync('/proc/' + process.ppid + '/status', 'utf8');
    const launcher = parentStatus.split(String.fromCharCode(10)).find(line => line.startsWith('PPid:')).slice(5).trim();
    fs.writeFileSync(attempt + '.key-sha256', new Bun.CryptoHasher('sha256').update(packet.input.apiKey).digest('hex'));
    if (packet.continuation) {
      fs.writeFileSync(attempt + '.continuation-sha256', new Bun.CryptoHasher('sha256').update(packet.continuation.source).digest('hex'));
    }
    fs.writeFileSync(attempt, fs.readlinkSync('/proc/' + launcher + '/exe'));
    while (fs.existsSync(jobs) && !fs.existsSync(attempt + '.result')) await Bun.sleep(20);
    if (fs.existsSync(attempt + '.result')) console.log(fs.readFileSync(attempt + '.result', 'utf8'));
    process.exit(0);
  }
  if (packet.source.includes('holdFixture')) {
    const fs = await import('node:fs');
    const pause = process.env.TMPDIR + '/pause-check';
    if (fs.existsSync(pause)) {
      fs.writeFileSync(pause + '.entered', '');
      while (fs.existsSync(pause)) await Bun.sleep(20);
    }
  }
  if (!packet.query) {
    if (!packet.sourceFile.startsWith('TheoremOSCommunity/') || !packet.source.includes('def Goal : Prop :=')) process.exit(2);
    if (packet.source.includes('invalidFixtureGoal')) process.exit(1);
  } else {
    if (packet.modules.length !== 1 || !packet.query.includes('Lean.collectAxioms') ||
        !packet.query.includes('Lean.Meta.isDefEq') || !packet.source.includes(':= by trivial')) process.exit(1);
    if (packet.source.includes('missingFixtureReceipt')) process.exit(0);
    const marker = packet.query.match(/THEOREMOS_CANDIDATE_TARGET_[0-9a-f]{32}/)[0];
    console.log(JSON.stringify({severity:'information',data:marker}));
  }
} else if (action === 'inspect') {
  const capture = captureFile(process.argv.at(-1));
  const format = process.argv.at(-2);
  if (!capture || !fs.existsSync(capture) || !format.includes('org.theoremos.proof-runtime')) process.exit(2);
  console.log('rust');
} else if (action === 'exec') {
  const [interactive, container, binary, subcommand] = process.argv.slice(3);
  const capture = captureFile(container);
  if (!capture || !fs.existsSync(capture)) process.exit(2);
  if (interactive !== '--interactive' || binary !== '/usr/local/bin/theorem-os' || subcommand !== '__web-proof-command') process.exit(2);
  const command = JSON.parse(await Bun.stdin.text());
  if (command.type !== 'capture') process.exit(2);
  fs.writeFileSync(capture + '.requested', JSON.stringify(command));
  console.log(fs.readFileSync(capture, 'utf8'));
} else if (action === 'rm') {
  const name = process.argv.at(-1);
  if (name.startsWith('theoremos-web-')) {
    const attempt = jobs + '.' + name.slice('theoremos-web-'.length);
    if (fs.existsSync(attempt + '.hold-cleanup')) {
      fs.writeFileSync(attempt + '.removing', '');
      while (fs.existsSync(jobs) && fs.existsSync(attempt + '.hold-cleanup')) await Bun.sleep(20);
    }
  }
  if (name.startsWith('theoremos-check-')) fs.appendFileSync(process.env.TMPDIR + '/editor-check-removals', name + '\\n');
  if (name.startsWith('theoremos-explain-')) {
    const attempt = explanations + '.' + name.slice('theoremos-explain-'.length);
    if (fs.existsSync(attempt + '.hold')) {
      fs.writeFileSync(attempt + '.removing', '');
      while (fs.existsSync(explanations) && fs.existsSync(attempt + '.hold')) await Bun.sleep(20);
    }
  }
} else { process.exit(1); }
`,
  );
  fs.chmodSync(docker, 0o700);
}
async function waitUntil(check: () => boolean | Promise<boolean>) {
  const deadline = Date.now() + 10000;
  while (!(await check())) {
    assert.ok(Date.now() < deadline, 'fixture did not reach the expected state');
    await delay(20);
  }
}
async function run(
  mode: 'public' | 'full' | 'email',
  exercise: (base: string) => Promise<void>,
  email?: { signup: 'open' },
) {
  const reservation = net.createServer();
  reservation.listen(0, '127.0.0.1');
  await once(reservation, 'listening');
  const port = (reservation.address() as net.AddressInfo).port;
  await new Promise<void>(resolve => reservation.close(() => resolve()));
  const base = 'http://127.0.0.1:' + port;
  const child = spawn(binary, mode === 'public' ? ['--public-only'] : ['--compatibility'], {
    cwd: checkout,
    env: {
      PATH: mode === 'public' ? '' : tools,
      TMPDIR: dir,
      THEOREMOS_WEB_PUBLIC_URL: base,
      THEOREMOS_WEB_PORT: String(port),
      THEOREMOS_WEB_STATIC_ROOT: mode !== 'full' && browserMode ? path.join(checkout, 'out/web') : assets,
      THEOREMOS_WEB_DATA_ROOT: data,
      THEOREMOS_WEB_AUTH: mode === 'email' ? 'email' : 'none',
      ...(mode === 'email'
        ? {
            THEOREMOS_WEB_SMTP_URL: 'log:',
            THEOREMOS_WEB_MAIL_FROM: 'TheoremOS <login@example.org>',
            THEOREMOS_WEB_SIGNUP: email?.signup ?? 'allowlist',
            THEOREMOS_WEB_ADMINS: 'staff@example.org',
            THEOREMOS_WEB_ALLOWLIST: 'configured@example.org',
            THEOREMOS_WEB_KEY_SECRET: '9'.repeat(64),
            THEOREMOS_WEB_ADMIN_KEYS: JSON.stringify({ sub2api: 'fixture-key' }),
            THEOREMOS_WEB_TERMS_VERSION: 'test-v1',
          }
        : {}),
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const exited = once(child, 'exit');
  let log = '';
  child.stderr.on('data', b => (log += b.toString()));
  child.stdout.on('data', b => (log += b.toString()));
  try {
    const deadline = Date.now() + 20_000;
    while (Date.now() < deadline && child.exitCode === null) {
      if ((await fetch(base + '/healthz', { signal: AbortSignal.timeout(1000) }).catch(() => undefined))?.ok) break;
      await delay(30);
    }
    assert.equal(child.exitCode, null, log);
    assert.ok(Date.now() < deadline, log);
    if (mode !== 'public') {
      const socketDir = fs.readdirSync(dir).find(name => name.startsWith('theoremos-web-'))!;
      assert.equal(fs.statSync(path.join(dir, socketDir)).mode & 0o777, 0o700);
    }
    await exercise(base);
  } finally {
    child.kill('SIGTERM');
    const guard = setTimeout(() => child.kill('SIGKILL'), 5000);
    try {
      const [code] = await exited;
      assert.equal(code, 0, log);
    } finally {
      clearTimeout(guard);
    }
  }
}

try {
  fs.mkdirSync(tools);
  fs.symlinkSync(process.execPath, path.join(tools, 'bun'));
  file(path.join(assets, 'index.html'), 'Workbench home');
  file(path.join(assets, 'community.html'), '<p>Community</p>'.repeat(300));
  const frontendBuild = { schema: 'theorem-os.web-build.v1', builtAt: '2026-01-01T00:00:00Z', digest: '4'.repeat(64) };
  file(path.join(assets, 'build-info.json'), JSON.stringify({ ...frontendBuild, internalPath: assets }));
  const record = (name: string, obj: unknown) => file(path.join(data, 'community', name), JSON.stringify(obj));
  record('tasks/T1/task.json', {
    id: 'T1',
    title: 'Fixture on the public board',
    status: 'open',
    openedAt: '2020-01-01T00:00:00Z',
    description: 'published text '.repeat(300),
    statement: 'True',
    tags: [],
    basePoints: 5,
    environment: 'standard',
    module: 'TheoremOSCommunity.T1',
    submissions: 2,
  });
  for (const [id, status, source] of [
    ['s11111111', 'accepted', 'public proof'],
    ['s22222222', 'rejected', 'private draft'],
  ])
    record('submissions/' + id + '.json', { id, taskId: 'T1', status, owner: 'a'.repeat(64), source });
  const shareToken = 'k'.repeat(32);
  const shareRecord = path.join(data, 'owners', 'd'.repeat(64), 'runs', 'fixture', 'share.json');
  file(
    path.join(data, 'shares', digest(shareToken) + '.json'),
    JSON.stringify({ ownerDigest: 'd'.repeat(64), runId: 'fixture' }),
  );
  file(
    shareRecord,
    JSON.stringify({ token: shareToken, snapshot: { title: 'Published snapshot' }, private: 'never returned' }),
  );
  await run('public', async base => {
    const request = (route: string, init?: RequestInit) => fetch(base + route, { redirect: 'manual', ...init });
    assert.equal((await request('/?lang=en')).headers.get('location'), '/community.html?lang=en');
    const ready = await request('/readyz');
    assert.equal(ready.status, 503);
    assert.equal((await ready.json()).nativeTeam, false);
    const product = await request('/api/product/status');
    assert.equal(product.status, 200);
    const publicState = await product.json();
    assert.deepEqual(publicState.service, {
      reachable: true,
      maintenance: false,
      writable: false,
      runtimeReady: false,
    });
    assert.equal(publicState.release.frontend.schema, frontendBuild.schema);
    const page = await request('/community.html', { headers: { 'Accept-Encoding': 'br' } });
    assert.equal(page.status, 200);
    assert.equal(page.headers.get('content-encoding'), 'br');
    assert.match(await page.text(), /Community|社区/);
    assert.equal(
      (await request('/community.html', { method: 'HEAD', headers: { 'Accept-Encoding': 'br' } })).headers.get('etag'),
      page.headers.get('etag'),
    );
    assert.equal(
      (
        await request('/community.html', {
          headers: { 'Accept-Encoding': 'br', 'If-None-Match': page.headers.get('etag')! },
        })
      ).status,
      304,
    );
    assert.equal((await request('/community.html', { headers: { Host: 'elsewhere.invalid' } })).status, 403);
    assert.equal((await request('/community.html', { headers: { Origin: 'https://elsewhere.invalid' } })).status, 403);
    for (const encoding of ['gzip', 'br']) {
      const res = await request('/api/community/overview', { headers: { 'Accept-Encoding': encoding } });
      assert.equal(res.headers.get('content-encoding'), encoding);
      const board = await res.json();
      assert.equal(board.totals.tasks, 1);
      assert.equal(board.readOnly, true);
      assert.equal(board.checker, false);
    }
    assert.equal((await (await request('/api/community/tasks/T1')).json()).task.statement, 'True');
    assert.equal(
      (await (await request('/api/community/submissions/s11111111')).json()).submission.source,
      'public proof',
    );
    assert.equal((await request('/api/community/submissions/s22222222')).status, 404);
    assert.equal((await request('/api/community/me')).status, 401);
    assert.equal((await request('/api/community/profile', { method: 'POST', body: '{}' })).status, 405);
    assert.equal(fs.existsSync(path.join(data, 'community/profiles')), false);
    if (browserMode) {
      const browser = await chromium.launch();
      try {
        const page = await browser.newPage();
        const errors: string[] = [];
        page.on('pageerror', error => errors.push(String(error)));
        page.on('response', res => {
          if (res.status() >= 400) errors.push(res.url());
        });
        await page.goto(base + '/?lang=en');
        await page.getByText('Fixture on the public board').click();
        await page.getByRole('heading', { name: 'Fixture on the public board' }).waitFor();
        assert.equal(await page.getByRole('tab', { name: 'Join' }).count(), 0);
        assert.deepEqual(errors, []);
      } finally {
        await browser.close();
      }
    }
  });
  await run('full', async base => {
    const libraryRoute = '/api/research/library/installed';
    const directoryRoute = libraryRoute + '?' + new URLSearchParams({ q: '尾概率 独立' });
    const library = await legacyRead(base, directoryRoute);
    assert.equal(library.status, 200);
    const published = library.body as { library: { catalogDigest: string }; items: { file: string }[] };
    const moduleRoute =
      libraryRoute +
      '/module?' +
      new URLSearchParams({
        file: published.items[0]!.file,
        catalogDigest: published.library.catalogDigest,
      });
    const detail = await legacyRead(base, moduleRoute);
    assert.equal(detail.status, 200);
    await withoutBackend(async () => {
      assert.deepEqual(await result(base, directoryRoute), library);
      assert.deepEqual(await result(base, moduleRoute), detail);
    });
    const legacyReady = await legacyRead(base, '/readyz', {});
    const legacyProduct = await legacyRead(base, '/api/product/status', {});
    const { checkedAt: _previous, ...expectedProduct } = legacyProduct.body as Record<string, unknown>;
    await withoutBackend(async () => {
      assert.deepEqual(await result(base, '/readyz', {}), legacyReady);
      const response = await fetch(base + '/api/product/status');
      assert.equal(response.status, legacyProduct.status);
      const { checkedAt, ...product } = await response.json();
      assert(Number.isFinite(Date.parse(checkedAt)));
      assert.deepEqual(product.release.frontend, frontendBuild);
      assert.deepEqual(product, expectedProduct);
    });
    let session!: Response;
    await withoutBackend(async () => {
      session = await fetch(base + '/api/session?runs');
    });
    assert.equal(session.status, 200);
    const cookie = session.headers.get('set-cookie')!.split(';')[0]!;
    const sessionBody = await session.json();
    const { csrfToken, runtime } = sessionBody;
    const legacySession = (await legacyRead(base, '/api/session?runs', { Cookie: cookie })).body as typeof sessionBody;
    assert.deepEqual(sessionBody, {
      ...legacySession,
      runs: { ...legacySession.runs, version: sessionBody.runs.version },
    });
    await withoutBackend(async () => {
      const next = await fetch(base + '/api/session?runs', { headers: { Cookie: cookie } });
      assert.deepEqual(await next.json(), sessionBody);
      assert.equal(next.headers.get('set-cookie'), session.headers.get('set-cookie'));
    });
    assert.equal(runtime.ready, false); // The isolated child PATH contains only Bun.
    const headers = { Cookie: cookie, 'X-CSRF-Token': csrfToken, 'Content-Type': 'application/json' };
    await withoutBackend(async () => {
      const owner = cookie.slice(cookie.indexOf('=') + 1);
      const id = 'f4dc23c1-7794-4310-9b59-8420044ea54d';
      const stored = path.join(data, 'owners', digest(owner), 'runs', id, 'run.json');
      const run = { id, title: 'Stored after startup', status: 'completed', events: [] };
      file(stored, JSON.stringify({ owner, run }));
      try {
        const list = await fetch(base + '/api/runs', {
          headers: { ...headers, 'If-None-Match': sessionBody.runs.version },
        });
        assert.equal(list.status, 200);
        assert.deepEqual(await list.json(), { runs: [run] });
        assert.deepEqual(await result(base, '/api/runs/' + id, headers), { status: 200, body: { run } });
        const newVersion = list.headers.get('etag');
        assert.ok(newVersion);
        const unchanged = await fetch(base + '/api/runs', {
          headers: { ...headers, 'If-None-Match': newVersion },
        });
        assert.equal(unchanged.status, 304);
      } finally {
        fs.rmSync(path.dirname(stored), { recursive: true });
      }
    });
    const checkProvider = (h: Record<string, string>, body: object) =>
      fetch(base + '/api/providers/sub2api/check', { method: 'POST', headers: h, body: JSON.stringify(body) });
    await withoutBackend(async () => {
      const body = { model: 'deepseek-flash' };
      assert.equal((await checkProvider({ 'Content-Type': 'application/json' }, body)).status, 401);
      assert.equal((await checkProvider({ ...headers, 'X-CSRF-Token': 'invalid' }, body)).status, 403);
      const missing = await checkProvider(headers, body);
      assert.equal(missing.status, 400);
      assert.deepEqual(await missing.json(), { error: '请填写 API Key。' });
    });
    const profile = await new Promise<{ status: number | undefined; text: string }>((resolve, reject) => {
      const req = http.request(base + '/api/community/profile', { method: 'POST', headers }, res => {
        let text = '';
        res.on('data', chunk => (text += chunk));
        res.on('end', () => resolve({ status: res.statusCode, text }));
      });
      req.on('error', reject);
      req.write('{"handle":');
      req.end('"reader"}');
    });
    assert.equal(profile.status, 200, profile.text);
    assert.equal(
      await (await fetch(base + '/api/community/me', { headers })).json().then(b => b.profile.handle),
      'reader',
    );
    assert.equal(
      (
        await fetch(base + '/api/community/profile', {
          method: 'POST',
          headers: { ...headers, Origin: 'https://elsewhere.invalid' },
          body: '{}',
        })
      ).status,
      403,
    );
    const write = (where: string, payload: unknown, h: Record<string, string> = headers) =>
      fetch(base + '/api/community/' + where, { method: 'POST', headers: h, body: JSON.stringify(payload) });
    const peer = await fetch(base + '/api/session'),
      peerSession = await peer.json();
    const otherHeaders = {
      Cookie: peer.headers.get('set-cookie')!.split(';')[0]!,
      'X-CSRF-Token': peerSession.csrfToken,
      'Content-Type': 'application/json',
    };
    const scenarios: [string, Record<string, string>, string][] = [
      ['profile', headers, '{"handle":"x"}'],
      ['profile', headers, '{"handle":"Valid","other":1}'],
      ['profile', { ...headers, 'X-CSRF-Token': '0000' }, '{}'],
      ['profile', { ...headers, 'Content-Type': 'text/plain' }, '{}'],
      ['profile', headers, '{invalid'],
      ['token', otherHeaders, '{}'],
      ['profile', { Authorization: 'Bearer invalid' }, '{}'],
      ['profile', headers, JSON.stringify({ handle: 'x'.repeat(160 * 1024) })],
    ];
    for (const [route, h, body] of scenarios) {
      const previous = await legacyRead(base, '/api/community/' + route, h, body);
      await withoutBackend(async () => {
        const res = await fetch(base + '/api/community/' + route, { method: 'POST', headers: h, body });
        assert.deepEqual({ status: res.status, body: await res.json() }, previous, route);
      });
    }
    await withoutBackend(async () => {
      const rename = await write('profile', { handle: 'ＲＥＡＤＥＲ' });
      assert.equal(rename.status, 200);
      assert.equal((await write('profile', { handle: 'reader' }, otherHeaders)).status, 409);
      assert.equal((await write('profile', { handle: 'reader' })).status, 200);
      const race = await Promise.all([
        write('profile', { handle: '共同名称' }),
        write('profile', { handle: '共同名称' }, otherHeaders),
      ]);
      assert.deepEqual(race.map(r => r.status).sort(), [200, 409]);
      const issuedA = await (await write('token', {})).json();
      const newTokens = await Promise.all([
        write('token', {}).then(r => r.json()),
        write('token', {}).then(r => r.json()),
      ]);
      const validity = await Promise.all(
        newTokens.map(({ token }) =>
          fetch(base + '/api/community/me', { headers: { Authorization: 'Bearer ' + token } }).then(r => r.status),
        ),
      );
      assert.deepEqual([...validity].sort(), [200, 401]);
      assert.equal(
        (await fetch(base + '/api/community/me', { headers: { Authorization: 'Bearer ' + issuedA.token } })).status,
        401,
      );
      const valid = newTokens[validity.indexOf(200)]!;
      for (const candidate of newTokens) {
        const status = await fetch(base + '/api/community/token/revoke', {
          method: 'POST',
          headers: { Authorization: 'Bearer ' + candidate.token },
          body: '{}',
        });
        assert.ok([401, 403].includes(status.status));
      }
      assert.equal((await write('token/revoke', {})).status, 200);
      assert.equal(
        (await fetch(base + '/api/community/me', { headers: { Authorization: 'Bearer ' + valid.token } })).status,
        401,
      );
      const control = path.join(data, 'operations/maintenance.json');
      file(control, JSON.stringify({ enabled: true }));
      assert.equal((await write('profile', { handle: 'during-maintenance' })).status, 503);
      assert.equal((await checkProvider(headers, { model: 'deepseek-flash', apiKey: 'fixture-key' })).status, 503);
      assert.equal((await (await fetch(base + '/readyz')).json()).maintenance, true);
      assert.equal((await (await fetch(base + '/api/product/status')).json()).service.maintenance, true);
      file(control, JSON.stringify({ enabled: false }));
    });
    const issued = await fetch(base + '/api/community/token', { method: 'POST', headers, body: '{}' });
    assert.equal(issued.status, 200);
    const { token } = await issued.json();
    const bearer = { Authorization: 'Bearer ' + token };
    const taskFixture = JSON.parse(fs.readFileSync(path.join(data, 'community/tasks/T1/task.json'), 'utf8'));
    for (const id of ['T2', 'T3', 'T4', 'T5', 'T6', 'T7'])
      record('tasks/' + id + '/task.json', { ...taskFixture, id, title: 'Fixture ' + id });
    const agentHeaders = { ...bearer, 'Content-Type': 'application/json' };
    const act = (id: string, action: string, h: Record<string, string>) => write('tasks/' + id + '/' + action, {}, h);
    const legacyBad = await legacyRead(base, '/api/community/tasks/T0/claim', agentHeaders, '{}');
    await withoutBackend(async () => {
      const reject = await act('T0', 'claim', agentHeaders);
      assert.deepEqual({ status: reject.status, body: await reject.json() }, legacyBad);
      const claim = await act('T1', 'claim', agentHeaders);
      assert.equal(claim.status, 200);
      const first = (await claim.json()).claimants[0];
      const renewal = await act('T1', 'claim', headers);
      assert.equal((await renewal.json()).claimants[0].claimedAt, first.claimedAt);
      const race = await Promise.all(['T2', 'T3', 'T4', 'T5'].map(id => act(id, 'claim', agentHeaders)));
      assert.deepEqual(race.map(r => r.status).sort(), [200, 200, 429, 429]);
      const open = await act('T1', 'release', agentHeaders);
      assert.equal((await open.json()).task.claims, 0);
      assert.equal((await act('T1', 'release', agentHeaders)).status, 200);
      const history = (await (await fetch(base + '/api/community/overview')).json()).activity;
      assert.equal(
        history.filter((r: { kind: string; taskId: string }) => r.taskId === 'T1' && r.kind === 'claimed').length,
        1,
      );
      assert.equal(
        history.filter((r: { kind: string; taskId: string }) => r.taskId === 'T1' && r.kind === 'released').length,
        1,
      );
      assert.equal((await act('T1', 'withdraw', agentHeaders)).status, 403);
      assert.equal((await act('T1', 'withdraw', headers)).status, 403);
    });
    const crossPaths = await Promise.all([
      legacyRead(base, '/api/community/tasks/T6/claim', agentHeaders, '{}'),
      act('T7', 'claim', agentHeaders),
    ]);
    assert.ok(crossPaths.some(x => x.status === 429));
    const myKey = digest(cookie.slice(cookie.indexOf('=') + 1));
    record('submissions/s33333333.json', {
      id: 's33333333',
      taskId: 'T1',
      status: 'rejected',
      owner: myKey,
      source: 'owner draft',
    });
    const cases: [string, Record<string, string>][] = [
      ['/api/community/overview', {}],
      ['/api/community/tasks/T1', {}],
      ['/api/community/me', {}],
      ['/api/community/me', { Cookie: cookie }],
      ['/api/community/me', bearer],
      ['/api/community/submissions/s33333333', bearer],
      ['/api/community/submissions/s33333333', { Cookie: cookie }],
      ['/api/community/submissions/s33333333', {}],
      ['/api/community/me', { Cookie: cookie, Authorization: 'Bearer invalid' }],
      ['/api/community/me', { Cookie: cookie, Authorization: 'Basic invalid' }],
      ['/api/share/' + shareToken, {}],
      ['/api/share/missing', {}],
    ];
    const legacy = await Promise.all(cases.map(([route, h]) => legacyRead(base, route, h)));
    await withoutBackend(async () => {
      assert.equal((await fetch(base + '/api/runs')).status, 401);
      for (const [i, [route, h]] of cases.entries()) assert.deepEqual(await result(base, route, h), legacy[i], route);
    });
    assert.equal(
      (await fetch(base + '/api/community/token/revoke', { method: 'POST', headers, body: '{}' })).status,
      200,
    );
    assert.equal((await result(base, '/api/community/me', bearer)).status, 401);
    file(shareRecord, JSON.stringify({ token: 'different', snapshot: { title: 'private' } }));
    assert.equal((await result(base, '/api/share/' + shareToken)).status, 404);
    const cancel = new AbortController();
    try {
      const sse = await fetch(base + '/api/runs/stream', {
        headers,
        signal: AbortSignal.any([cancel.signal, AbortSignal.timeout(5000)]),
      });
      assert.match(sse.headers.get('content-type') || '', /text\/event-stream/);
      const reader = sse.body!.getReader();
      let text = '';
      while (!text.includes('event: runs-changed')) {
        const chunk = await reader.read();
        assert.equal(chunk.done, false);
        text += new TextDecoder().decode(chunk.value);
      }
      assert.match(text, /data: /);
    } finally {
      cancel.abort();
    }
  });
  const seededSessions = ['staff@example.org', 'reader@example.org'].map((login, i) => {
    const id = String(i + 2).repeat(64),
      account = { id: 'person-' + i, email: login };
    file(
      path.join(data, 'accounts', digest(login) + '.json'),
      JSON.stringify({ ...account, createdAt: new Date(i).toISOString(), termsVersion: 'test-v1' }),
    );
    const session = { id, csrf: 'a'.repeat(64), touchedAt: Date.now(), account };
    const sessionPath = path.join(data, 'sessions', digest(id) + '.json');
    file(sessionPath, JSON.stringify(session));
    file(
      path.join(data, 'usage', digest(account.id) + '.json'),
      JSON.stringify({
        schema: 'theorem-os.web-usage.v1',
        accountId: account.id,
        windowStart: Date.now(),
        windowEnd: Date.now() + 600000,
        counts: { runs: 3, formalizations: 1, explanations: 2 },
      }),
    );
    return { cookie: 'theoremos_session=' + id, sessionPath, session, login };
  });
  file(path.join(data, 'allowlist.txt'), '# file allowlist\nREADER@example.org # approved\n');
  const authStore = new WebStorage(data);
  const localAccount = await new WebAuth(
    { smtpUrl: 'log:', from: 'test@example.org', allowlist: [] },
    authStore,
  ).createUsernameAccount('local-reader', 'disposable test password');
  const vault = new WebKeyVault(Buffer.from('9'.repeat(64), 'hex'), authStore);
  vault.save('person-0', 'sub2api', 'http://host.docker.internal:8080/v1', 'disposable-secret-1234');
  const adminOwner = 'account:person-0';
  const catalog = buildTheoremKnowledge([
    {
      name: 'Saved.identity',
      file: 'Submission.lean',
      type: 'forall (n : Nat), n = n',
      typeKind: 'closed-task-type',
      kind: 'lemma',
      description: 'Saved fixture identity.',
      premises: ['n : Nat'],
      dependencies: { statement: [], proof: [], tasks: [], coverage: 'recorded' },
      files: {
        'Submission.lean': 'namespace Saved\nlemma identity (n : Nat) : n = n := by rfl\nend Saved\n',
        'lean-toolchain': 'leanprover/lean4:v4.36.0\n',
      },
      provenance: {
        kind: 'solver-check',
        problemId: 'fixture-identity',
        source: 'saved/state.json',
        sourceDigest: digest('fixture-state'),
        environmentDigest: digest('fixture-environment'),
        runId: 'fixture-run',
        checkedCommit: 'a'.repeat(40),
        receiptIds: ['fixture-receipt'],
      },
    },
  ]);
  const { digest: catalogDigest } = new WebKnowledgeService(authStore).importCatalog(adminOwner, catalog);
  const adminDirectory = path.join(data, 'owners', digest(adminOwner));
  file(path.join(adminDirectory, 'module-plans.json'), JSON.stringify([{ id: 'fixture-plan', name: 'Private plan' }]));
  file(
    path.join(adminDirectory, 'runs', '10101010-1010-4010-8010-101010101010', 'run.json'),
    JSON.stringify({
      owner: adminOwner,
      run: {
        id: '10101010-1010-4010-8010-101010101010',
        providerId: 'sub2api',
        status: 'cancelled',
        events: [],
        createdAt: new Date().toISOString(),
      },
    }),
  );
  const ownedId = '10101010-1010-4010-8010-101010101010';
  const ownFile = (suffix: string, content: unknown) =>
    file(path.join(adminDirectory, 'runs', ownedId, suffix), JSON.stringify(content));
  ownFile('events/4.json', { sequence: 4, type: 'recovered', message: 'saved event' });
  ownFile('actions/1.json', { sequence: 1, kind: 'read' });
  ownFile('commands/' + digest('old') + '.json', {
    id: 'old',
    status: 'applied',
    guidance: { id: 'old', status: 'applied' },
  });
  ownFile('share.json', { token: 'X'.repeat(32), createdAt: '2024-01-01T00:00:00Z', snapshot: {} });
  const fixtureProof = 'theorem recorded : True := by trivial';
  const blob = digest(fixtureProof);
  ownFile('source-blobs/' + blob + '.json', fixtureProof);
  const check = {
    id: 'old-check',
    taskId: 'goal/a',
    taskVersion: 'v1',
    commit: 'abc',
    record: {
      statementHash: 'v1',
      leanStatementHash: 'v1',
      originalProblemPassed: false,
      passed: true,
    },
  };
  ownFile('observations/1.json', {
    sequence: 1,
    webRunId: ownedId,
    solverRunId: 'solver-id',
    observedAt: '2024-01-01T00:00:00Z',
    snapshot: { runId: 'solver-id' },
    inspection: { tasks: [], edits: [] },
    guidance: [],
    coverage: { sources: 'recorded', checks: 'recorded' },
    sources: [
      {
        taskId: 'goal/a',
        taskVersion: 'v1',
        commit: 'abc',
        source: { sha256: blob },
        dependencySources: [{ file: 'Dep.lean', source: { sha256: blob } }],
      },
    ],
    checks: [check, check],
  });
  const maintenanceFile = path.join(data, 'operations', 'maintenance.json');
  file(maintenanceFile, JSON.stringify({ enabled: true }));
  await run('email', async base => {
    await withoutBackend(async () => {
      const parameters = [
        '',
        'lang=en',
        'returnTo=invite&invite=' + 'a'.repeat(43),
        'returnTo=workspace&tab=collections&q=你好+你&offset=00003&lang=zh',
        'returnTo=library&type=skill&entry=first&author=person&environment=mathlib',
        'returnTo=problem&task=a:1&snapshot=' + '0'.repeat(64),
        'returnTo=theorems&id=abc&revise=b&run=abc',
        'entry=statement&environment=standard',
        'entry=lean&template=polynomial&lang=en',
        'run=0123a&view=route&recovery=retry',
        'chat=' + 'a'.repeat(36) + '&message=' + 'b'.repeat(36),
        'budgetRun=abc&budgetTokens=200',
        'libraryTrial=trial&trialDigest=' + 'f'.repeat(64),
        'researchAsset=valid_name&researchVersion=v0.1.0',
        'returnTo=https://example.invalid&lang=en',
        'lang=zh&lang=en',
      ];
      for (const route of ['/', '/%69ndex.html', '/dir%2F..%2Findex.html']) {
        for (const query of parameters) {
          const response = await fetch(base + route + '?' + query, { redirect: 'manual' });
          assert.equal(response.status, 302);
          assert.equal(response.headers.get('location'), '/login.html' + workbenchReturn(query));
        }
      }
    });
    assert.equal((await fetch(base + '/community.html')).status, 200);
    for (const [i, entry] of seededSessions.entries()) {
      const headers = { Cookie: entry.cookie };
      const legacy = await legacyRead(base, '/api/community/me', headers);
      const previousSession = await legacyRead(base, '/api/session?runs', headers);
      assert.equal(legacy.status, 200);
      if (i === 0) {
        const { account } = previousSession.body as { account: { savedKeys: unknown; serverKeys: unknown } };
        assert.deepEqual(
          (previousSession.body as { runs: { runs: { id: string }[] } }).runs.runs.map(r => r.id),
          ['10101010-1010-4010-8010-101010101010'],
        );
        assert.equal((previousSession.body as { maintenance: boolean }).maintenance, true);
        assert.deepEqual(account.savedKeys, [{ providerId: 'sub2api', ending: '1234' }]);
        assert.deepEqual(account.serverKeys, ['sub2api']);
      }
      await withoutBackend(async () => {
        const updated = await result(base, '/api/session?runs', headers);
        assert.equal(updated.status, previousSession.status);
        const legacyBody = previousSession.body as typeof updated.body;
        assert.deepEqual(updated.body, {
          ...legacyBody,
          runs: { ...legacyBody.runs, version: updated.body.runs.version },
        });
        const list = await fetch(base + '/api/runs', { headers });
        assert.equal(list.headers.get('etag'), updated.body.runs.version);
        assert.deepEqual(await list.json(), { runs: updated.body.runs.runs });
        const actual = await result(base, '/api/community/me', headers);
        assert.deepEqual(actual, legacy);
        assert.ok(actual.body && typeof actual.body === 'object' && 'admin' in actual.body);
        assert.equal(actual.body.admin, i === 0);
        assert.equal(
          (
            await result(base, '/api/community/me', {
              Cookie: entry.cookie.replace('theoremos_session', 'theoremos_bootstrap'),
            })
          ).status,
          401,
        );
      });
    }
    const overviewHeaders = { Cookie: seededSessions[0]!.cookie };
    const previousOverview = await legacyRead(base, '/api/admin/overview', overviewHeaders);
    assert.equal(previousOverview.status, 200);
    await withoutBackend(async () => {
      const actual = await result(base, '/api/admin/overview', overviewHeaders);
      assert.deepEqual(actual, previousOverview);
      assert.ok(!JSON.stringify(actual.body).includes('person-0'));
    });
    const operationsPath = '/api/admin/operations';
    const legacyOperations = await legacyRead(base, operationsPath, { Cookie: seededSessions[0]!.cookie });
    await withoutBackend(async () => {
      const [admin, reader] = seededSessions;
      const headers = (entry: (typeof seededSessions)[number]) => ({
        Cookie: entry.cookie,
        'X-CSRF-Token': entry.session.csrf,
        'Content-Type': 'application/json',
      });
      const change = (headers: Record<string, string>, enabled: unknown) =>
        fetch(base + '/api/admin/maintenance', { method: 'PUT', headers, body: JSON.stringify({ enabled }) });
      const adminHeaders = headers(admin!);
      const status = await result(base, operationsPath, { Cookie: admin!.cookie });
      assert.equal(status.status, 200);
      assert.equal(legacyOperations.status, 200);
      // Free space can change while the requests run. Every other field must match the workbench.
      const { disk, ...snapshot } = status.body;
      const { disk: legacyDisk, ...expected } = legacyOperations.body as typeof status.body;
      assert.deepEqual(snapshot, expected);
      assert.ok(disk.availableBytes > 0 && disk.availableBytes <= disk.totalBytes);
      assert.equal(disk.totalBytes, legacyDisk.totalBytes);
      assert.equal((await result(base, operationsPath)).status, 401);
      assert.equal((await result(base, operationsPath, headers(reader!))).status, 403);
      assert.equal((await change({}, false)).status, 401);
      const bootstrap = await fetch(base + '/api/session');
      const visitor = {
        Cookie: bootstrap.headers.get('set-cookie')!.split(';')[0]!,
        'X-CSRF-Token': (await bootstrap.json()).csrfToken,
        'Content-Type': 'application/json',
      };
      assert.equal((await result(base, operationsPath, visitor)).status, 403);
      assert.equal((await change(visitor, false)).status, 403);
      assert.equal((await change(headers(reader!), false)).status, 403);
      assert.equal((await change({ ...adminHeaders, 'X-CSRF-Token': 'wrong' }, false)).status, 403);
      assert.equal((await change(adminHeaders, 'false')).status, 400);
      assert.equal((await result(base, '/api/product/status')).body.service.maintenance, true);
      const account = path.join(data, 'accounts', digest(admin!.login) + '.json');
      const accepted = fs.readFileSync(account, 'utf8');
      file(account, JSON.stringify({ ...JSON.parse(accepted), termsVersion: 'before' }));
      try {
        assert.equal((await result(base, operationsPath, adminHeaders)).status, 428);
        assert.equal((await change(adminHeaders, false)).status, 428);
      } finally {
        file(account, accepted);
      }
      for (const enabled of [false, true, false]) {
        const reply = await change(adminHeaders, enabled);
        assert.equal(reply.status, 200);
        assert.deepEqual(await reply.json(), { maintenance: enabled });
        const stored = JSON.parse(fs.readFileSync(maintenanceFile, 'utf8'));
        assert.equal(stored.enabled, enabled);
        assert.equal(new Date(stored.updatedAt).toISOString(), stored.updatedAt);
        assert.equal((await result(base, '/api/product/status')).body.service.maintenance, enabled);
        assert.equal((await result(base, '/api/session', adminHeaders)).body.maintenance === true, enabled);
        if (enabled) {
          const admission = await fetch(base + '/api/runs', { method: 'POST', headers: adminHeaders, body: '{}' });
          assert.equal(admission.status, 503);
          assert.match((await admission.json()).error, /服务正在维护/u);
        }
      }
    });
    await withoutBackend(async () => {
      const admin = seededSessions[0]!;
      const headers = { Cookie: admin.cookie, 'X-CSRF-Token': admin.session.csrf, 'Content-Type': 'application/json' };
      const withdraw = await fetch(base + '/api/community/tasks/T5/withdraw', { method: 'POST', headers, body: '{}' });
      assert.equal(withdraw.status, 200);
      assert.equal((await fetch(base + '/api/community/tasks/T5')).status, 404);
      assert.equal(
        (await fetch(base + '/api/community/tasks/T5/withdraw', { method: 'POST', headers, body: '{}' })).status,
        409,
      );
    });
    const runHeaders = { Cookie: seededSessions[0]!.cookie },
      other = { Cookie: seededSessions[1]!.cookie };
    const ratesPath = '/api/research/workspace/rates';
    const rate = { providerId: 'fixture', model: 'saved-model', currency: 'USD', perMillion: 1.25 };
    file(path.join(adminDirectory, 'usage-rates.json'), JSON.stringify([rate]));
    const legacyRates = await legacyRead(base, ratesPath, runHeaders);
    assert.deepEqual(legacyRates, { status: 200, body: { items: [rate] } });
    await withoutBackend(async () => {
      const admin = seededSessions[0]!;
      const headers = { ...runHeaders, 'X-CSRF-Token': admin.session.csrf, 'Content-Type': 'application/json' };
      const save = (model: typeof rate, ref: string, csrf = admin.session.csrf) =>
        fetch(base + ratesPath, {
          method: 'PUT',
          headers: { ...headers, 'X-CSRF-Token': csrf },
          body: JSON.stringify({ ...model, requestId: ref }),
        });
      assert.deepEqual(await result(base, ratesPath, runHeaders), legacyRates);
      assert.deepEqual(await result(base, ratesPath, other), { status: 200, body: { items: [] } });
      assert.equal((await result(base, ratesPath)).status, 401);
      assert.equal((await save(rate, 'csrf', 'wrong')).status, 403);
      assert.equal((await save({ ...rate, perMillion: -1 }, 'validation')).status, 400);
      const account = path.join(data, 'accounts', digest(admin.login) + '.json');
      const accepted = fs.readFileSync(account, 'utf8');
      file(account, JSON.stringify({ ...JSON.parse(accepted), termsVersion: 'before' }));
      try {
        assert.deepEqual(await result(base, ratesPath, runHeaders), legacyRates);
        assert.equal((await save(rate, 'terms')).status, 428);
      } finally {
        file(account, accepted);
      }
      const maintenance = fs.readFileSync(maintenanceFile, 'utf8');
      file(maintenanceFile, JSON.stringify({ enabled: true }));
      try {
        assert.deepEqual(await result(base, ratesPath, runHeaders), legacyRates);
        assert.equal((await save(rate, 'maintenance')).status, 503);
      } finally {
        file(maintenanceFile, maintenance);
      }
      const updates = [
        { ...rate, perMillion: 2.5 },
        { ...rate, model: 'other-model', currency: 'CNY', perMillion: 10 },
      ];
      await Promise.all(
        updates.map(async (item, index) => {
          const response = await save(item, `update-${index}`);
          assert.equal(response.status, 200);
          assert.deepEqual(await response.json(), { item });
        }),
      );
      const listed = await result(base, ratesPath, runHeaders);
      assert.deepEqual(
        listed.body.items.sort((a: typeof rate, b: typeof rate) => a.model.localeCompare(b.model)),
        updates.toSorted((a, b) => a.model.localeCompare(b.model)),
      );
      assert.deepEqual(await result(base, ratesPath, other), { status: 200, body: { items: [] } });
    });
    assert.deepEqual(await legacyRead(base, ratesPath, runHeaders), await result(base, ratesPath, runHeaders));
    for (const [endpoint, headers] of [
      ['/api/team-profiles', runHeaders],
      ['/api/module-registry', runHeaders],
      ['/api/module-plans', runHeaders],
      ['/api/module-plans', other],
    ] as const) {
      const expected = await legacyRead(base, endpoint, headers);
      assert.equal(expected.status, 200);
      await withoutBackend(async () => assert.deepEqual(await result(base, endpoint, headers), expected, endpoint));
    }
    await withoutBackend(async () => {
      const route = base + '/api/module-plans';
      const headers = {
        ...runHeaders,
        'X-CSRF-Token': seededSessions[0]!.session.csrf,
        'Content-Type': 'application/json',
      };
      const plan = {
        scheduler: 'continuation',
        context: 'essential',
        custom: [
          {
            id: 'check',
            slot: 'M1',
            name: '检查',
            mode: 'append',
            enabled: true,
            instructions: 'Check the frozen targets.',
          },
        ],
      } as const;
      const write = (body: unknown, csrf = true) =>
        fetch(route, {
          method: 'POST',
          headers: csrf ? headers : { ...headers, 'X-CSRF-Token': 'invalid' },
          body: JSON.stringify(body),
        });
      assert.equal((await write({ name: 'Plan', plan }, false)).status, 403);
      const created = await write({ name: ' Plan ', plan });
      const body = await created.json();
      assert.equal(created.status, 200, JSON.stringify(body));
      const saved = body.plan;
      assert.equal(saved.name, 'Plan');
      assert.deepEqual(
        saved.configuration,
        freezeModuleConfiguration({
          ...plan,
          custom: plan.custom.map(rule => ({ ...rule })),
        }),
      );
      assert.equal((await write({ name: 'plan', plan })).status, 409);
      const edits = await Promise.all(
        ['Revised plan A', 'Revised plan B'].map(name =>
          write({ id: saved.id, baseUpdatedAt: saved.updatedAt, name, plan }),
        ),
      );
      assert.deepEqual(edits.map(response => response.status).sort(), [200, 409]);
      const updated = (await edits.find(response => response.ok)!.json()).plan;
      assert.equal(updated.createdAt, saved.createdAt);
      assert.equal((await result(base, '/api/module-plans', other)).body.plans.length, 0);
      const remove = (at: string) =>
        fetch(route + '/' + saved.id + '?updatedAt=' + encodeURIComponent(at), { method: 'DELETE', headers });
      assert.equal((await remove(saved.updatedAt)).status, 409);
      assert.equal((await remove(updated.updatedAt)).status, 200);
      assert.equal((await result(base, '/api/module-plans', runHeaders)).body.plans.length, 1);
    });
    const knowledge = '/api/knowledge/';
    const entry = knowledge + catalog.entries[0]!.id;
    const knowledgeCases = [
      [knowledge + 'catalogs', runHeaders, 200],
      [knowledge + 'catalogs', other, 200],
      [knowledge + 'search?q=identity', runHeaders, 200],
      [knowledge + 'search?q=identity', other, 200],
      [knowledge + 'search?q=identity&catalogDigest=' + catalogDigest, other, 404],
      [knowledge + 'search?q=&limit=34', runHeaders, 400],
      [entry, runHeaders, 200],
      [entry + '?view=source&file=Submission.lean&name=Saved.identity', runHeaders, 200],
      [entry + '?view=metadata&field=type', runHeaders, 200],
      [entry + '?view=dependencies', runHeaders, 200],
      [entry + '?view=consumers', runHeaders, 200],
      [entry, other, 404],
    ] as const;
    for (const [endpoint, headers, status] of knowledgeCases) {
      const expected = await legacyRead(base, endpoint, headers);
      assert.equal(expected.status, status, endpoint);
      await withoutBackend(async () => assert.deepEqual(await result(base, endpoint, headers), expected, endpoint));
    }
    const route = '/api/runs/' + ownedId;
    const sampleRoute = '/api/runs/00000000-0000-4000-8000-00000000a001';
    await compareProofDownload(base, sampleRoute, other);
    const pages = [
      '',
      '/snapshot',
      '/outline',
      '/verification-kit',
      '/observation',
      '/events',
      '/events?after=0x4',
      '/events?after=-1',
      '/actions',
      '/actions?after=3.5',
      '/share',
      '/commands/old',
      '/guidance/old',
      '/commands/unknown',
      '/guidance/unknown',
    ];
    for (const [prefix, headers, paths] of [
      [route, runHeaders, pages],
      [route, other, pages],
      [
        sampleRoute,
        other,
        ['', '/outline', '/events?after=2', '/actions?after=1', '/observation', '/snapshot', '/share'],
      ],
    ] as const) {
      for (const suffix of paths) {
        const expected = await legacyRead(base, prefix + suffix, headers);
        await withoutBackend(async () => {
          const res = await fetch(base + prefix + suffix, { headers });
          assert.deepEqual({ status: res.status, body: await res.json() }, expected, prefix + suffix);
          if (suffix === '/snapshot' && res.ok)
            assert.match(res.headers.get('content-disposition')!, /-snapshot\.json/);
        });
      }
    }
    for (const suffix of [
      '/tasks/goal%2Fa/source?version=v1&commit=abc',
      '/tasks/missing/source',
      '/checks/old-check',
      '/checks/missing',
    ]) {
      const expected = await legacyRead(base, route + suffix, runHeaders);
      await withoutBackend(async () => assert.deepEqual(await result(base, route + suffix, runHeaders), expected));
    }
    for (const prefix of [route, sampleRoute]) {
      const expected = await legacyRead(base, prefix + '/download', runHeaders);
      assert.equal(expected.status, 200);
      await withoutBackend(async () => {
        const res = await fetch(base + prefix + '/download', { headers: runHeaders });
        assert.equal(res.status, 200);
        const received = await res.json();
        const { summary, ...payload } = received;
        const { digest: receiptDigest, ...identity } = summary;
        assert.equal(digest(canonicalMathJson({ ...payload, identity }) + '\n'), receiptDigest);
        const normalized = (bundle: typeof received) => {
          const { id, createdAt, digest, ...rest } = bundle.summary;
          assert.equal(typeof id, 'string');
          assert.equal(typeof createdAt, 'string');
          assert.equal(typeof digest, 'string');
          return { ...bundle, summary: rest };
        };
        assert.deepEqual(normalized(received), normalized(expected.body));
        if (prefix === route) {
          assert.equal(received.sources.length, 1);
          assert.equal(received.checks.length, 1);
          assert.equal(received.checks[0].record.passed, false);
          assert.equal(received.sourceBlobs[blob], fixtureProof);
          const archived = 'archives/' + summary.id + '.json';
          ownFile(archived, received);
          const saved = await result(base, route + '/archives/' + summary.id, runHeaders);
          assert.deepEqual(saved, { status: 200, body: received });
          ownFile(archived, { ...received, events: [] });
          assert.equal((await result(base, route + '/archives/' + summary.id, runHeaders)).status, 500);
          assert.equal((await result(base, route + '/archives/' + summary.id, other)).status, 404);
        }
      });
    }
    const archiveHeaders = { ...runHeaders, 'X-CSRF-Token': seededSessions[0]!.session.csrf };
    const nativeArchive = await withoutBackend(async () => {
      const archive = (endpoint: string, authorization: Record<string, string>) =>
        fetch(base + endpoint + '/archive', { method: 'POST', headers: authorization });
      const cancel = (endpoint: string, authorization: Record<string, string>) =>
        fetch(base + endpoint + '/cancel', { method: 'POST', headers: authorization });
      const jobsSocket = path.join(path.dirname(backendSocket()), 'jobs.sock');
      fs.renameSync(jobsSocket, jobsSocket + '.paused');
      let made: Response;
      try {
        assert.equal((await archive(route, runHeaders)).status, 403);
        assert.equal((await archive(route, { ...other, 'X-CSRF-Token': seededSessions[1]!.session.csrf })).status, 404);
        assert.equal((await archive(sampleRoute, archiveHeaders)).status, 403);
        assert.equal((await cancel(route, runHeaders)).status, 403);
        assert.equal((await cancel(route, { ...other, 'X-CSRF-Token': seededSessions[1]!.session.csrf })).status, 404);
        assert.equal((await cancel(sampleRoute, archiveHeaders)).status, 403);
        const cancelled = await result(base, route, runHeaders);
        for (let retry = 0; retry < 2; retry++) {
          const replay = await cancel(route, archiveHeaders);
          assert.equal(replay.status, 200);
          assert.deepEqual(await replay.json(), cancelled.body);
        }
        const acceptedId = '12121212-1212-4212-8212-121212121212';
        const accepted = {
          id: acceptedId,
          status: 'running',
          result: { status: 'evaluated_passed', proof: fixtureProof },
          events: [],
          createdAt: new Date().toISOString(),
        };
        const acceptedFile = path.join(adminDirectory, 'runs', acceptedId, 'run.json');
        file(acceptedFile, JSON.stringify({ owner: adminOwner, run: accepted }));
        try {
          const acceptedReplay = await cancel('/api/runs/' + acceptedId, archiveHeaders);
          assert.equal(acceptedReplay.status, 200);
          assert.deepEqual(await acceptedReplay.json(), { run: accepted });
        } finally {
          fs.unlinkSync(acceptedFile);
          fs.rmdirSync(path.dirname(acceptedFile));
        }
        made = await archive(route, archiveHeaders);
      } finally {
        fs.renameSync(jobsSocket + '.paused', jobsSocket);
      }
      assert.equal(made.status, 200, await made.clone().text());
      const { archive: summary } = await made.json();
      const downloaded = await result(base, route + '/archives/' + summary.id, runHeaders);
      assert.equal(downloaded.status, 200);
      assert.deepEqual(downloaded.body.summary, summary);
      assert.equal(downloaded.body.sourceBlobs[blob], fixtureProof);
      const { digest: checksum, ...identity } = summary;
      const { summary: _, ...bundle } = downloaded.body;
      assert.equal(digest(canonicalMathJson({ ...bundle, identity }) + '\n'), checksum);
      const loaded = await result(base, route, runHeaders);
      assert.ok(loaded.body.run.archives.some((row: { id: string }) => row.id === summary.id));
      return summary;
    });
    const legacyArchive = await legacyRead(base, route + '/archive', archiveHeaders, '{}');
    assert.equal(legacyArchive.status, 200);
    assert.deepEqual(
      (await result(base, route, runHeaders)).body.run.archives.map((row: { id: string }) => row.id).sort(),
      [nativeArchive.id, (legacyArchive.body as { archive: { id: string } }).archive.id].sort(),
    );
    assert.ok(authStore.getRun(adminOwner, ownedId)?.archives?.some(row => row.id === nativeArchive.id));
    for (const prefix of [route, sampleRoute]) {
      const old = (await legacyRead(base, prefix + '/trajectory', runHeaders)).body as {
        trajectory: {
          instance: string;
          revision: number;
          cursor: number;
          versions: { taskId: string; commit: string }[];
        };
      };
      assert.ok(old.trajectory.versions.length);
      const page = await withoutBackend(() => result(base, prefix + '/trajectory', runHeaders));
      assert.equal(page.status, 200);
      const { instance, ...visible } = page.body.trajectory;
      assert.deepEqual({ ...visible, instance: old.trajectory.instance }, old.trajectory);
      const query = 'after=' + visible.cursor + '&since=' + visible.revision + '&instance=';
      const next = await legacyRead(base, prefix + '/trajectory?' + query + old.trajectory.instance, runHeaders);
      const again = await withoutBackend(() => result(base, prefix + '/trajectory?' + query + instance, runHeaders));
      assert.deepEqual(
        { ...again.body.trajectory, instance: old.trajectory.instance },
        (next.body as typeof old).trajectory,
      );
      for (const version of old.trajectory.versions.slice(0, 4)) {
        const endpoint =
          prefix + '/trajectory/version?' + new URLSearchParams({ task: version.taskId, commit: version.commit });
        const detail = await legacyRead(base, endpoint, runHeaders);
        const resultPage = await withoutBackend(() => result(base, endpoint, runHeaders));
        assert.deepEqual(resultPage, detail);
      }
    }
    // The fixture supplies the isolated worker's protocol. The release listener, account token,
    // admission, queue consumer and public board all use their normal production paths.
    installChecker();
    try {
      const admin = seededSessions[0]!;
      const precheckHeaders = {
        Cookie: admin.cookie,
        'X-CSRF-Token': admin.session.csrf,
        'Content-Type': 'application/json',
      };
      const check = (body: object, headers = precheckHeaders, signal?: AbortSignal) =>
        fetch(base + '/api/precheck', { method: 'POST', headers, body: JSON.stringify(body), signal });
      const packet = { source: 'theorem editorInput : True := by sorry', environment: 'standard' };
      const checks = path.join(dir, 'editor-checks');
      const started = path.join(dir, 'editor-check-started');
      const removals = path.join(dir, 'editor-check-removals');
      const queue = async () => (await result(base, operationsPath, precheckHeaders)).body.queues.precheck;
      const precheck = async (response: Response) => {
        assert.equal(response.status, 200);
        return (await response.json()).precheck;
      };
      await withoutBackend(async () => {
        assert.equal((await check(packet, { ...precheckHeaders, 'X-CSRF-Token': 'invalid' })).status, 403);
        assert.equal((await check({ ...packet, environment: 'unknown' })).status, 400);
        const invalid = await precheck(await check({ ...packet, source: 'def onlyDefinition := 0' }));
        assert.equal(invalid.status, 'invalid');
        assert.equal(invalid.diagnostics[0].code, 'lean_task_targets_missing');
        assert.equal(fs.existsSync(checks), false);
        const ready = await precheck(await check(packet));
        assert.deepEqual(ready, { status: 'ready', environment: 'standard', targets: 1, sorries: 1, diagnostics: [] });
        const compileCount = fs.readFileSync(checks, 'utf8');
        assert.deepEqual(await precheck(await check(packet)), { ...ready, cached: true });
        assert.equal(fs.readFileSync(checks, 'utf8'), compileCount);

        const suspended = check({ ...packet, source: packet.source + '\n-- holdEditorCheck', checkScope: 'editor-a' });
        const other = check({
          ...packet,
          source: 'theorem other : True := by sorry\n-- holdEditorCheck',
          checkScope: 'editor-b',
        });
        await waitUntil(async () => (await queue()).running === 2);
        await waitUntil(
          () => fs.existsSync(started) && fs.readFileSync(checks, 'utf8').trim().split('\n').length === 3,
        );
        const aborted = new AbortController();
        const waiting = check(
          { ...packet, checkScope: 'editor-c', source: 'theorem queued : True := by trivial' },
          precheckHeaders,
          aborted.signal,
        );
        const disconnected = assert.rejects(waiting, { name: 'AbortError' });
        await waitUntil(async () => (await queue()).queued === 1);
        aborted.abort();
        await disconnected;
        await waitUntil(async () => (await queue()).queued === 0);
        const errors = await precheck(
          await check({ ...packet, source: 'theorem badEditorCheck : True := unknown', checkScope: 'editor-a' }),
        );
        assert.equal((await suspended).status, 409);
        assert.equal(errors.status, 'errors');
        assert.deepEqual(errors.diagnostics, [
          { severity: 'error', message: 'unknown identifier', line: 1, column: 34, endLine: 1, endColumn: 41 },
        ]);
        assert.equal((await queue()).running, 1);
        const replacement = await precheck(await check({ ...packet, checkScope: 'editor-b' }));
        assert.equal(replacement.cached, true);
        assert.equal((await other).status, 409);
        assert.deepEqual(await queue(), { running: 0, queued: 0 });
        assert.deepEqual(
          fs.readFileSync(removals, 'utf8').trim().split('\n').sort(),
          fs.readFileSync(checks, 'utf8').trim().split('\n').sort(),
        );
        assert.deepEqual(await precheck(await check({ ...packet, researchSelection: {} })), { ...ready, cached: true });
        const withLibrary = await precheck(
          await check({
            environment: 'mathlib',
            researchSelection: {},
            source:
              'import Submission.Library.TheoremOS.BooleanCube.Influence\n\ntheorem imported : True := by trivial',
          }),
        );
        assert.deepEqual(withLibrary, {
          status: 'complete',
          environment: 'mathlib',
          targets: 1,
          sorries: 0,
          diagnostics: [],
        });
      });
      await withoutBackend(async () => {
        const admin = seededSessions[0]!;
        const headers = {
          Cookie: admin.cookie,
          'X-CSRF-Token': admin.session.csrf,
          'Content-Type': 'application/json',
        };
        const post = (route: string, body: unknown, hdrs: Record<string, string> = headers) =>
          fetch(base + '/api/community/' + route, { method: 'POST', headers: hdrs, body: JSON.stringify(body) });
        assert.equal((await post('profile', { handle: 'fixture-admin' })).status, 200);
        const { token } = await (await post('token', {})).json();
        const agent = { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' };
        const draft = { title: 'Release integration', environment: 'standard', statement: 'True' };
        const listTasks = () => fs.readdirSync(path.join(data, 'community/tasks')).sort();
        const beforeTasks = listTasks();
        assert.equal((await post('tasks', draft, agent)).status, 403);
        assert.equal((await post('tasks', { ...draft, actor: { admin: true } })).status, 400);
        assert.equal((await post('tasks', { ...draft, basePoints: null })).status, 400);
        assert.equal((await post('tasks', { ...draft, statement: '#eval 0' })).status, 400);
        assert.equal(fs.existsSync(path.join(path.dirname(backendSocket()), 'checker.sock')), false);
        const docker = path.join(tools, 'docker');
        fs.renameSync(docker, docker + '.paused');
        try {
          assert.equal((await post('tasks', draft)).status, 503);
        } finally {
          fs.renameSync(docker + '.paused', docker);
        }
        assert.deepEqual(listTasks(), beforeTasks);
        assert.equal((await post('tasks', { ...draft, statement: 'invalidFixtureGoal' })).status, 400);
        assert.deepEqual(listTasks(), beforeTasks);
        const pause = path.join(dir, 'pause-check');
        file(pause, '');
        const compiling = post('tasks', { ...draft, statement: 'True -- holdFixture' });
        await waitUntil(() => fs.existsSync(pause + '.entered'));
        file(maintenanceFile, JSON.stringify({ enabled: true }));
        fs.unlinkSync(pause);
        assert.equal((await compiling).status, 503);
        fs.unlinkSync(pause + '.entered');
        file(maintenanceFile, JSON.stringify({ enabled: false }));
        assert.deepEqual(listTasks(), beforeTasks);
        const published = await post('tasks', draft);
        assert.equal(published.status, 201);
        const { task } = await published.json();
        const source = 'import ' + task.module + '\n\ntheorem solution : ' + task.module + '.Goal := by trivial\n';
        assert.equal((await post('submissions', { taskId: task.id, source: source + '#eval 0' }, agent)).status, 400);
        assert.equal((await (await fetch(base + '/api/community/tasks/' + task.id)).json()).task.submissions, 0);
        const unverified = await post(
          'submissions',
          { taskId: task.id, source: source + '-- missingFixtureReceipt\n' },
          agent,
        );
        assert.equal(unverified.status, 202);
        const { submission: unchecked } = await unverified.json();
        const unverifiedUrl = '/api/community/submissions/' + unchecked.id;
        await waitUntil(async () => (await result(base, unverifiedUrl, agent)).body.submission?.status === 'rejected');
        assert.equal((await fetch(base + unverifiedUrl)).status, 404);
        const admission = await post('submissions', { taskId: task.id, source }, agent);
        assert.equal(admission.status, 202);
        const { submission } = await admission.json();
        const url = '/api/community/submissions/' + submission.id;
        const deadline = Date.now() + 10000;
        while (
          Date.now() < deadline &&
          (await (await fetch(base + url, { headers: agent })).json()).submission?.status !== 'accepted'
        )
          await delay(20);
        {
          assert.equal((await (await fetch(base + url)).json()).submission.source, source);
          const detail = await (await fetch(base + '/api/community/tasks/' + task.id)).json();
          assert.equal(detail.task.status, 'solved');
          assert.equal(detail.task.submissions, 2);
          assert.equal(detail.task.solver, 'fixture-admin');
        }
      });
    } finally {
      fs.unlinkSync(path.join(tools, 'docker'));
    }
    const bootstrap = await fetch(base + '/api/session');
    const bootstrapCookie = bootstrap.headers.get('set-cookie')!.split(';')[0]!;
    const bootstrapCsrf = (await bootstrap.json()).csrfToken;
    let signed!: Response;
    await withoutBackend(async () => {
      const headers = { Cookie: bootstrapCookie, 'X-CSRF-Token': bootstrapCsrf, 'Content-Type': 'application/json' };
      const post = (path: string, data: unknown) =>
        fetch(base + '/api/auth/' + path, { method: 'POST', headers, body: JSON.stringify(data) });
      const captcha = await (await post('captcha', {})).json();
      assert.match(captcha.image, /^data:image\/svg\+xml;base64,/);
      assert.equal(
        (await post('code', { captchaId: captcha.id, captcha: 'incorrect', email: 'test@example.org' })).status,
        400,
      );
      assert.equal((await post('verify', { email: 'test@example.org', code: '000000' })).status, 400);
      signed = await fetch(base + '/api/auth/password/login', {
        method: 'POST',
        headers: {
          Cookie: bootstrapCookie,
          'X-CSRF-Token': bootstrapCsrf,
          'Content-Type': 'application/json',
        },
        body: JSON.stringify({
          login: localAccount.username,
          password: 'disposable test password',
          terms: true,
          termsVersion: 'test-v1',
        }),
      });
    });
    assert.equal(signed.status, 200);
    const credential = signed.headers.getSetCookie()[0]!.split(';')[0]!;
    const signedCsrf = (await signed.json()).csrfToken;
    assert.notEqual(credential, bootstrapCookie);
    await withoutBackend(async () => {
      const headers = { Cookie: credential, 'X-CSRF-Token': signedCsrf, 'Content-Type': 'application/json' };
      const key = (method: string, body?: object) =>
        fetch(base + '/api/auth/keys/sub2api', { method, headers, ...(body ? { body: JSON.stringify(body) } : {}) });
      assert.equal((await key('PUT', { apiKey: 'bad' })).status, 400);
      const saved = await key('PUT', { apiKey: 'disposable-vault-5432' });
      assert.equal(saved.status, 200);
      assert.deepEqual((await saved.json()).savedKeys, [{ providerId: 'sub2api', ending: '5432' }]);
      assert.equal(
        vault.get(localAccount.id, 'sub2api', 'http://host.docker.internal:8080/v1'),
        'disposable-vault-5432',
      );
      assert.equal(vault.get(localAccount.id, 'sub2api', 'https://other.example'), undefined);
      assert.deepEqual((await (await key('DELETE')).json()).savedKeys, []);
      assert.equal(vault.get(localAccount.id, 'sub2api', 'http://host.docker.internal:8080/v1'), undefined);
    });
    if (browserMode) {
      const browser = await chromium.launch();
      try {
        const page = await browser.newPage();
        await page.goto(base + '/login.html?lang=en');
        await page.locator('#use-password').click();
        await page.locator('#password-submit:enabled').waitFor();
        await page.fill('#password-email', localAccount.username!);
        await page.fill('#login-password', 'disposable test password');
        await page.check('#accept-terms');
        await withoutBackend(async () => {
          const response = page.waitForResponse(r => r.url().endsWith('/api/auth/password/login'));
          await page.click('#password-submit');
          assert.equal((await response).status(), 200);
          assert.equal((await page.request.get(base + '/')).status(), 200);
          assert.equal(
            (await (await page.request.get(base + '/api/session')).json()).account.username,
            localAccount.username,
          );
        });
      } finally {
        await browser.close();
      }
    }
    const pending = http.request(base + '/api/community/profile', {
      method: 'POST',
      headers: {
        Cookie: credential,
        'X-CSRF-Token': signedCsrf,
        'Content-Type': 'application/json',
      },
    });
    const uploaded = new Promise<number | undefined>((resolve, reject) => {
      pending.on('response', response => {
        response.resume();
        response.on('end', () => resolve(response.statusCode));
      });
      pending.on('error', reject);
    });
    pending.write('{"handle":');
    const streamAbort = AbortSignal.timeout(5000);
    let stream!: Response;
    await withoutBackend(async () => {
      const headers = { Cookie: credential };
      const list = await fetch(base + '/api/runs', { headers });
      assert.equal(list.status, 200);
      assert.deepEqual(await list.json(), { runs: [] });
      assert.equal(
        (await fetch(base + '/api/runs', { headers: { ...headers, 'If-None-Match': list.headers.get('etag')! } }))
          .status,
        304,
      );
      stream = await fetch(base + '/api/runs/stream', { headers, signal: streamAbort });
    });
    assert.equal(stream.status, 200);
    const reader = stream.body!.getReader();
    assert.equal((await reader.read()).done, false);
    await withoutBackend(async () => {
      const who = await result(base, '/api/session', { Cookie: credential });
      assert.equal(who.body.account.username, localAccount.username);
      assert.equal(who.body.account.passwordSet, true);
      assert.equal(who.body.csrfToken, signedCsrf);
      const logout = await fetch(base + '/api/auth/logout', {
        method: 'POST',
        headers: { Cookie: credential, 'X-CSRF-Token': signedCsrf },
      });
      assert.equal(logout.status, 200);
      assert.equal((await result(base, '/api/community/me', { Cookie: credential })).status, 401);
      while (!(await reader.read()).done) {
        /* drain any bytes sent before revocation */
      }
    });
    pending.end('"too-late"}');
    assert.equal(await uploaded, 401);
    const removed = seededSessions[1]!;
    const allowlist = path.join(data, 'allowlist.txt');
    const preserved = '# file allowlist\r\nREADER@example.org # approved\r\nreader@example.org # duplicate\n';
    file(allowlist, preserved + '\n\n');
    await withoutBackend(async () => {
      const admin = seededSessions[0]!;
      const headers = { Cookie: admin.cookie, 'X-CSRF-Token': admin.session.csrf, 'Content-Type': 'application/json' };
      const change = (method: string, email: string, h = headers) =>
        fetch(base + '/api/admin/allowlist', { method, headers: h, body: JSON.stringify({ email }) });
      assert.equal((await change('POST', 'invalid')).status, 400);
      assert.equal((await change('POST', 'new@example.org', { ...headers, Cookie: removed.cookie })).status, 403);
      assert.equal((await change('DELETE', removed.login, { ...headers, 'X-CSRF-Token': 'wrong' })).status, 403);
      for (const email of ['staff@example.org', 'configured@example.org']) {
        assert.equal((await change('POST', email)).status, 200);
        assert.equal((await change('DELETE', email)).status, 409);
      }
      assert.equal((await change('DELETE', 'absent@example.org')).status, 404);
      assert.equal(fs.readFileSync(allowlist, 'utf8'), preserved + '\n\n');
      const added = await change('POST', ' NEW@Example.org ');
      assert.equal(added.status, 200);
      assert.deepEqual(await added.json(), (await result(base, '/api/admin/overview', headers)).body);
      assert.equal((await change('POST', 'new@example.org')).status, 200);
      assert.equal(fs.readFileSync(allowlist, 'utf8'), preserved + 'new@example.org\n');
      assert.equal(fs.statSync(allowlist).mode & 0o777, 0o600);
      assert.equal((await change('DELETE', removed.login)).status, 200);
      assert.equal(fs.readFileSync(allowlist, 'utf8'), '# file allowlist\r\nnew@example.org\n');
      assert.equal(fs.existsSync(removed.sessionPath), false);
      assert.equal((await result(base, '/api/community/me', { Cookie: removed.cookie })).status, 401);
      assert.equal((await change('POST', removed.login)).status, 200);
      // A stale disk record after failed deletion must not revive a revoked in-memory session.
      file(removed.sessionPath, JSON.stringify(removed.session));
      assert.equal((await result(base, '/api/community/me', { Cookie: removed.cookie })).status, 401);
    });
    const session = await fetch(base + '/api/session');
    const cookie = session.headers.get('set-cookie')!.split(';')[0]!;
    const csrf = (await session.json()).csrfToken;
    let logout!: Response;
    await withoutBackend(async () => {
      assert.equal(
        (
          await fetch(base + '/api/auth/logout', {
            method: 'POST',
            headers: { Cookie: cookie, 'X-CSRF-Token': 'wrong' },
          })
        ).status,
        403,
      );
      logout = await fetch(base + '/api/auth/logout', {
        method: 'POST',
        headers: { Cookie: cookie, 'X-CSRF-Token': csrf },
      });
    });
    assert.equal(logout.status, 200);
    assert.deepEqual(
      logout.headers.getSetCookie().map(s => s.split('=')[0]),
      ['theoremos_session', 'theoremos_bootstrap'],
    );
  });
  // The second server also loads an owned candidate whose report includes a helper, nonstandard axiom,
  // floating point metrics and a long Unicode declaration type.
  const proofId = '30303030-3030-4030-8030-303030303030';
  const original = 'namespace Verified\ntheorem target : True := by sorry\nend Verified\n';
  const proof = 'namespace Verified\nlemma help : True := by trivial\ntheorem target : True := help\nend Verified\n';
  const explanationTarget = 'Verified.target';
  const explanationBinding = { proof, target: explanationTarget, language: 'zh', environment: 'standard' } as const;
  const explanationEvidence = (source = proof) =>
    webExplanationEvidence({
      ...explanationBinding,
      proof: source,
      units: [
        { name: 'Verified.help', kind: 'theorem', snippet: 'lemma help : True := by trivial' },
        {
          name: explanationTarget,
          kind: 'theorem',
          snippet: 'theorem target : True := help',
          uses: ['Verified.help'],
        },
      ],
    });
  const evidence = explanationEvidence();
  const explanationDir = path.join(adminDirectory, 'runs', proofId, 'explanations', digest('zh\n' + explanationTarget));
  const explanationRecord = path.join(explanationDir, 'record.json');
  const explanationFile = path.join(explanationDir, 'evidence.json');
  file(
    explanationRecord,
    JSON.stringify({
      runId: proofId,
      status: 'approved',
      target: explanationTarget,
      language: 'zh',
      createdAt: '2026-01-01T00:00:00.000Z',
      document: { stale: true },
    }),
  );
  file(explanationFile, JSON.stringify(evidence));
  const targetRow = {
    theoremName: 'Verified.target',
    axioms: ['propext', 'custom'],
    elaboratedDeclarationType: 'a'.repeat(1999) + '𝔸',
    declarationReferences: { proof: [{ name: 'Verified.help' }] },
  };
  file(
    path.join(adminDirectory, 'runs', proofId, 'run.json'),
    JSON.stringify({
      owner: adminOwner,
      run: {
        id: proofId,
        providerId: 'sub2api',
        environment: 'standard',
        status: 'completed',
        source: original,
        events: [],
        createdAt: new Date().toISOString(),
        result: {
          status: 'evaluated_failed',
          proof,
          report: { score: 1e-7, evaluator: { verification: { verification: { results: [targetRow] } } } },
        },
      },
    }),
  );
  await run(
    'email',
    async base => {
      const admin = seededSessions[0]!,
        member = seededSessions[1]!;
      const headers = {
        Cookie: admin.cookie,
        'X-CSRF-Token': admin.session.csrf,
        'Content-Type': 'application/json',
      };
      const prefix = '/api/runs/' + proofId;
      await compareProofDownload(base, prefix, headers);
      const hostedOutline = await legacyRead(base, prefix + '/outline', headers);
      assert.equal(hostedOutline.status, 200);
      await withoutBackend(async () => {
        assert.deepEqual(await result(base, prefix + '/outline', headers), hostedOutline);
        assert.equal((await result(base, prefix + '/outline', { Cookie: member.cookie })).status, 404);
      });
      const query = new URLSearchParams({ target: explanationTarget, language: 'zh' });
      const item = prefix + '/explanations/item?' + query;
      const markdown = prefix + '/explanations/markdown?' + query;
      const legacyItem = await legacyRead(base, item, headers);
      const legacyOverview = await legacyRead(base, prefix + '/explanations', headers);
      assert.equal(legacyOverview.status, 200);
      assert.equal(legacyItem.status, 200);
      assert.equal((legacyItem.body as any).explanation.document.target, explanationTarget);
      await withoutBackend(async () => {
        assert.deepEqual(await result(base, prefix + '/explanations', headers), legacyOverview);
        assert.deepEqual(await result(base, item, headers), legacyItem);
        assert.equal((await result(base, item, { Cookie: member.cookie })).status, 404);
        assert.equal((await result(base, item)).status, 401);
        assert.equal((await result(base, item.replace(explanationTarget, 'Verified.help'), headers)).status, 400);
        const download = await fetch(base + markdown, { headers });
        const expected = verifyExplanationEvidence(evidence, explanationBinding).markdown;
        assert.equal(download.status, 200);
        assert.equal(download.headers.get('content-type'), 'text/markdown; charset=utf-8');
        assert.equal(download.headers.get('content-length'), String(Buffer.byteLength(expected)));
        assert.equal(
          download.headers.get('content-disposition'),
          'attachment; filename="theoremos-30303030-Verified.target-zh.md"',
        );
        assert.equal(download.headers.get('cache-control'), 'no-store');
        assert.equal(await download.text(), expected);
        for (const [changedEvidence, reason] of [
          [{ ...evidence, proofMarkdownSha256: '0'.repeat(64) }, 'explanation_evidence_invalid'],
          [explanationEvidence('-- Different proof source\n' + proof), 'explanation_evidence_mismatch'],
        ] as const) {
          file(explanationFile, JSON.stringify(changedEvidence));
          const changed = await result(base, item, headers);
          assert.equal(changed.status, 200);
          assert.equal(changed.body.explanation.reason, reason);
          assert.equal(changed.body.explanation.document, undefined);
          assert.equal((await result(base, markdown, headers)).status, 409);
        }
      });
      await withoutBackend(async () => {
        assert.equal((await fetch(base + '/api/auth/captcha', { method: 'POST', headers })).status, 200);
        const edit = (method: string) =>
          fetch(base + '/api/admin/allowlist', {
            method,
            headers,
            body: JSON.stringify({ email: member.login }),
          });
        assert.equal((await edit('DELETE')).status, 200);
        assert.equal((await result(base, '/api/community/me', { Cookie: member.cookie })).status, 200);
        assert.equal((await edit('POST')).status, 200);
      });
    },
    { signup: 'open' },
  );
  const acceptedIds = ['40404040-4040-4040-8040-404040404040', '50505050-5050-4050-8050-505050505050'];
  for (const [i, { session }] of seededSessions.entries()) {
    const acceptedId = acceptedIds[i]!;
    const owner = 'account:' + session.account.id;
    file(
      path.join(data, 'owners', digest(owner), 'runs', acceptedId, 'run.json'),
      JSON.stringify({
        owner,
        run: {
          id: acceptedId,
          providerId: 'sub2api',
          environment: 'standard',
          model: 'deepseek-flash',
          effort: 'medium',
          status: 'completed',
          source: original,
          events: [],
          createdAt: new Date().toISOString(),
          result: { status: 'evaluated_passed', proof },
        },
      }),
    );
  }
  installChecker();
  const explanationsMode = path.join(dir, 'explanations-mode');
  const jobsMode = path.join(dir, 'jobs-mode');
  const [admin, member] = seededSessions;
  const explanationHeaders = (entry: (typeof seededSessions)[number]) => ({
    Cookie: entry.cookie,
    'X-CSRF-Token': entry.session.csrf,
    'Content-Type': 'application/json',
  });
  const adminHeaders = explanationHeaders(admin!);
  const memberHeaders = explanationHeaders(member!);
  const overview = '/api/runs/' + acceptedIds[0] + '/explanations';
  const memberOverview = '/api/runs/' + acceptedIds[1] + '/explanations';
  const target = explanationTarget;
  const route = (operation: 'item' | 'cancel', language: string) =>
    overview + '/' + operation + '?' + new URLSearchParams({ target, language });
  const item = (language: string) => route('item', language);
  const cancel = (language: string) => route('cancel', language);
  const withoutBunDispatch = <T>(exercise: () => Promise<T>) =>
    withoutBackend(async () => {
      const socket = path.join(path.dirname(backendSocket()), 'jobs.sock');
      fs.renameSync(socket, socket + '.paused');
      try {
        return await exercise();
      } finally {
        fs.renameSync(socket + '.paused', socket);
      }
    });
  const workerKeyHash = (id: string) => fs.readFileSync(explanationsMode + '.' + id + '.started', 'utf8');
  const memberUsageFile = path.join(data, 'usage', digest(member!.session.account.id) + '.json');
  const explanationsUsed = () => JSON.parse(fs.readFileSync(memberUsageFile, 'utf8')).counts.explanations;
  const explicitKey = 'fixture-member-explanation-key';
  const submitExplanation = (
    base: string,
    prefix: string,
    headers: Record<string, string>,
    language: string,
    apiKey?: string,
  ) =>
    fetch(base + prefix, {
      method: 'POST',
      headers,
      body: JSON.stringify({ target, language, apiKey }),
    });
  const recordFile = (language: string) =>
    path.join(
      data,
      'owners',
      digest(adminOwner),
      'runs',
      acceptedIds[0]!,
      'explanations',
      digest(language + '\n' + target),
      'record.json',
    );
  const interrupted: Array<{ file: string; record: string; id: string; language: string }> = [];
  file(explanationsMode, '');
  try {
    await run('email', async base => {
      const start = async (language: string) => {
        const added = await withoutBunDispatch(() => submitExplanation(base, overview, adminHeaders, language));
        const body = await added.json();
        assert.equal(added.status, 201, JSON.stringify(body));
        return body.explanation.id as string;
      };
      const initial = await result(base, overview, adminHeaders);
      assert.equal(initial.status, 200, JSON.stringify(initial.body));
      assert.deepEqual(initial, await legacyRead(base, overview, adminHeaders));
      const generation = (initial.body as WebExplanationOverview).generation;
      assert.ok(generation.available);
      assert.equal(generation.key, 'saved');
      assert.equal((await result(base, memberOverview, memberHeaders)).body.generation.key, 'required');
      const running = await start('zh');
      assert.equal(
        (await fetch(base + '/api/auth/keys/sub2api', { method: 'DELETE', headers: adminHeaders })).status,
        200,
      );
      assert.equal((await result(base, overview, adminHeaders)).body.generation.key, 'server');
      const queued = await start('en');
      await waitUntil(
        async () => (await result(base, item('zh'), adminHeaders)).body.explanation?.progress?.tokens === 19,
      );
      assert.equal(workerKeyHash(running), digest('disposable-secret-1234'));
      const hosted = await legacyRead(base, overview, adminHeaders);
      await withoutBackend(async () => {
        const current = await result(base, overview, adminHeaders);
        assert.deepEqual(current, hosted);
        assert.deepEqual((current.body as WebExplanationOverview).explanations[1]!.queue, { position: 1, ahead: 1 });
        assert.equal((await result(base, item('zh'), adminHeaders)).body.explanation.progress.tokens, 19);
        assert.deepEqual((await result(base, memberOverview, memberHeaders)).body.explanations, []);
        assert.equal((await result(base, item('zh'), memberHeaders)).status, 404);
      });
      for (const [method, url] of [
        ['POST', cancel('zh')],
        ['DELETE', item('en')],
      ] as const) {
        const foreign = await fetch(base + url, { method, headers: memberHeaders });
        assert.equal(foreign.status, 404, await foreign.text());
      }
      const mutate = (method: string, url: string) => fetch(base + url, { method, headers: adminHeaders });
      for (const language of ['zh', 'en']) assert.equal((await mutate('DELETE', item(language))).status, 409);
      const cancelAndDelete = async (language: string, id: string) => {
        const cancelled = await mutate('POST', cancel(language));
        assert.equal(cancelled.status, 200);
        assert.equal((await cancelled.json()).explanation.status, 'cancelled');
        const stored = (await result(base, item(language), adminHeaders)).body.explanation;
        assert.equal(stored.id, id);
        assert.equal(stored.status, 'cancelled');
        assert.equal(stored.queue, undefined);
        const deleted = await mutate('DELETE', item(language));
        assert.equal(deleted.status, 200);
        assert.deepEqual(await deleted.json(), { deleted: true });
        assert.equal((await result(base, item(language), adminHeaders)).status, 404);
      };
      await withoutBackend(async () => {
        assert.equal((await fetch(base + cancel('en'), { method: 'POST' })).status, 401);
        assert.equal(
          (await fetch(base + item('en'), { method: 'DELETE', headers: { Cookie: admin!.cookie } })).status,
          403,
        );
        assert.equal((await mutate('POST', cancel('invalid'))).status, 400);
        assert.equal((await mutate('DELETE', item('en').replace(target, 'Verified.help'))).status, 400);
        await cancelAndDelete('en', queued);
      });
      assert.ok(!fs.existsSync(explanationsMode + '.' + queued + '.started'));

      // Hold cleanup after Docker forwards a complete result. Cancel, delete and
      // re-enqueue before the old operation can return to the scheduler.
      const oldAttempt = explanationsMode + '.' + running;
      file(oldAttempt + '.hold', '');
      file(oldAttempt + '.result', JSON.stringify({ type: 'result', status: 'approved', evidence }));
      let runningAgain: string;
      let queuedAgain: string;
      try {
        await waitUntil(() => fs.existsSync(oldAttempt + '.removing'));
        await withoutBackend(() => cancelAndDelete('zh', running));
        runningAgain = await start('zh');
        queuedAgain = await start('en');
      } finally {
        fs.unlinkSync(oldAttempt + '.hold');
      }
      assert.notEqual(runningAgain, running);
      assert.notEqual(queuedAgain, queued);
      await waitUntil(async () => {
        const current = (await result(base, item('zh'), adminHeaders)).body.explanation;
        return current?.id === runningAgain && current.status === 'running' && current.progress?.tokens === 19;
      });
      assert.equal(workerKeyHash(runningAgain), digest('fixture-key'));
      const newEvidence = path.join(path.dirname(recordFile('zh')), 'evidence.json');
      assert.ok(!fs.existsSync(newEvidence));
      assert.ok(!fs.existsSync(explanationsMode + '.' + queued + '.started'));
      // Preserve the real on-disk state before shutdown finalizes it. Restore these
      // records after shutdown so the second listener starts at the crash boundary.
      for (const [language, id, status] of [
        ['zh', runningAgain, 'running'],
        ['en', queuedAgain, 'queued'],
      ] as const) {
        const name = recordFile(language);
        const record = fs.readFileSync(name, 'utf8');
        assert.equal(JSON.parse(record).status, status);
        interrupted.push({ file: name, record, language, id });
      }
      // Keep the queued attempt from starting while the replacement publishes.
      await cancelAndDelete('en', queuedAgain);
      file(
        explanationsMode + '.' + runningAgain + '.result',
        JSON.stringify({ type: 'result', status: 'approved', evidence }),
      );
      await waitUntil(async () => {
        const current = (await result(base, item('zh'), adminHeaders)).body.explanation;
        assert.notEqual(current?.status, 'error', current?.reason);
        return current?.status === 'approved';
      });
      assert.deepEqual(JSON.parse(fs.readFileSync(newEvidence, 'utf8')), evidence);
      await withoutBackend(async () => {
        const approved = await result(base, item('zh'), adminHeaders);
        assert.equal(approved.status, 200);
        assert.equal(approved.body.explanation.id, runningAgain);
        assert.equal(approved.body.explanation.document.target, target);
        const download = await fetch(base + overview + '/markdown?' + new URLSearchParams({ target, language: 'zh' }), {
          headers: adminHeaders,
        });
        assert.equal(download.status, 200);
        assert.equal(await download.text(), verifyExplanationEvidence(evidence, explanationBinding).markdown);
        assert.equal((await mutate('DELETE', item('zh'))).status, 200);
      });
      assert.ok(!fs.existsSync(newEvidence));
      await withoutBunDispatch(async () => {
        const before = explanationsUsed();
        const missingKey = await submitExplanation(base, memberOverview, memberHeaders, 'zh');
        assert.equal(missingKey.status, 400);
        const wrongCsrf = await submitExplanation(
          base,
          memberOverview,
          { ...memberHeaders, 'X-CSRF-Token': 'wrong' },
          'zh',
          explicitKey,
        );
        assert.equal(wrongCsrf.status, 403);
        assert.equal(explanationsUsed(), before);
        const created = await submitExplanation(base, memberOverview, memberHeaders, 'zh', explicitKey);
        const createdText = await created.text();
        assert.equal(created.status, 201, createdText);
        assert.ok(!createdText.includes(explicitKey));
        const id = JSON.parse(createdText).explanation.id;
        const query = new URLSearchParams({ target, language: 'zh' });
        const itemUrl = memberOverview + '/item?' + query;
        await waitUntil(
          async () => (await result(base, itemUrl, memberHeaders)).body.explanation?.progress?.tokens === 19,
        );
        assert.equal(workerKeyHash(id), digest(explicitKey));
        assert.equal(explanationsUsed(), before + 1);
        const duplicate = await submitExplanation(base, memberOverview, memberHeaders, 'zh', explicitKey);
        assert.equal(duplicate.status, 409, await duplicate.text());
        assert.equal(explanationsUsed(), before + 1);
        const stopped = await fetch(base + memberOverview + '/cancel?' + query, {
          method: 'POST',
          headers: memberHeaders,
        });
        assert.equal(stopped.status, 200);
        assert.equal((await fetch(base + itemUrl, { method: 'DELETE', headers: memberHeaders })).status, 200);
      });
    });
    for (const entry of interrupted) file(entry.file, entry.record);
    file(jobsMode, '');
    try {
      await run('email', async base => {
        await withoutBackend(async () => {
          for (const { id, language } of interrupted) {
            const recovered = await result(base, item(language), adminHeaders);
            assert.equal(recovered.status, 200);
            assert.equal(recovered.body.explanation.id, id);
            assert.equal(recovered.body.explanation.status, 'error');
            assert.equal(recovered.body.explanation.reason, 'explanation_interrupted');
            assert.equal(recovered.body.explanation.queue, undefined);
            assert.ok(recovered.body.explanation.finishedAt);
          }
          assert.deepEqual((await result(base, memberOverview, memberHeaders)).body.explanations, []);
        });
        const queued = interrupted.find(record => record.language === 'en')!;
        assert.ok(!fs.existsSync(explanationsMode + '.' + queued.id + '.started'));

        const before = explanationsUsed();
        const admitted = await fetch(base + '/api/runs', {
          method: 'POST',
          headers: memberHeaders,
          body: JSON.stringify({
            providerId: 'sub2api',
            apiKey: 'automatic-explanation-fixture',
            model: 'deepseek-flash',
            effort: 'high',
            task: 'Synthetic automatic explanation fixture',
            source: original,
            environment: 'standard',
            workers: 1,
            coordination: 'independent',
            researchMode: 'skill',
            autoExplain: true,
            explanationLanguage: 'zh',
          }),
        });
        const admittedBody = await admitted.json();
        assert.equal(admitted.status, 201, JSON.stringify(admittedBody));
        const id = admittedBody.run.id;
        await waitUntil(() => fs.existsSync(jobsMode + '.' + id));
        assert.equal(explanationsUsed(), before);
        const prefix = '/api/runs/' + id + '/explanations';
        const query = new URLSearchParams({ target, language: 'zh' });
        const explanation = async () => (await result(base, prefix + '/item?' + query, memberHeaders)).body.explanation;
        await withoutBunDispatch(async () => {
          file(
            jobsMode + '.' + id + '.result',
            JSON.stringify({
              type: 'result',
              result: { status: 'evaluated_passed', proof, report: { fixture: true } },
            }),
          );
          await waitUntil(async () => (await explanation())?.progress?.tokens === 19);
          assert.equal((await explanation()).automatic, true);
          assert.equal(explanationsUsed(), before + 1);
        });
        const runWhileExplaining = await fetch(base + '/api/runs/' + id, { method: 'DELETE', headers: memberHeaders });
        assert.equal(runWhileExplaining.status, 409);
        const cancelled = await fetch(base + prefix + '/cancel?' + query, { method: 'POST', headers: memberHeaders });
        assert.equal(cancelled.status, 200);
        assert.equal((await cancelled.json()).explanation.status, 'cancelled');
        assert.equal(explanationsUsed(), before + 1);
        await withoutBunDispatch(async () => {
          const aboveQuota = await submitExplanation(base, memberOverview, memberHeaders, 'en', explicitKey);
          assert.equal(aboveQuota.status, 429, await aboveQuota.text());
          assert.deepEqual((await result(base, memberOverview, memberHeaders)).body.explanations, []);
          assert.equal(explanationsUsed(), before + 1);
        });
        assert.equal((await fetch(base + '/api/runs/' + id, { method: 'DELETE', headers: memberHeaders })).status, 200);
      });
    } finally {
      fs.unlinkSync(jobsMode);
    }
  } finally {
    fs.unlinkSync(explanationsMode);
  }
  installChecker();
  file(jobsMode, '');
  const continuation = {
    runId: ownedId,
    taskId: 'goal/a',
    commit: 'f'.repeat(40),
    taskVersion: 'v2',
    label: 'saved v2',
  };
  const savedFile = 'Saved.lean';
  const savedEnvironment = digest('replayed environment');
  ownFile('observations/2.json', {
    sequence: 2,
    webRunId: ownedId,
    solverRunId: 'solver-id',
    observedAt: '2024-01-02T00:00:00Z',
    snapshot: { runId: 'solver-id' },
    inspection: { tasks: [], edits: [] },
    guidance: [],
    coverage: { sources: 'recorded', checks: 'recorded' },
    sources: [
      {
        taskId: continuation.taskId,
        taskVersion: continuation.taskVersion,
        commit: continuation.commit,
        file: savedFile,
        source: { sha256: blob },
        sourceDigest: blob,
        environmentDigest: savedEnvironment,
        scope: 'owned-file',
      },
    ],
    checks: [],
  });
  try {
    await run('email', async base => {
      const admin = seededSessions[0]!;
      const headers = { Cookie: admin.cookie, 'X-CSRF-Token': admin.session.csrf, 'Content-Type': 'application/json' };
      const post = (route: string, data: unknown) =>
        fetch(base + route, { method: 'POST', headers, body: JSON.stringify(data) });
      const keyRoute = base + '/api/auth/keys/sub2api';
      const held = 'fixture-saved-proof-key';
      assert.equal(
        (await fetch(keyRoute, { method: 'PUT', headers, body: JSON.stringify({ apiKey: held }) })).status,
        200,
      );
      const workerKey = (id: string) => fs.readFileSync(jobsMode + '.' + id + '.key-sha256', 'utf8');
      const draft = {
        providerId: 'sub2api',
        apiKey: 'fixture-no-network',
        model: 'deepseek-flash',
        effort: 'high',
        task: 'isolated fixture',
        environment: 'standard',
        source: 'theorem fixture : True := by trivial',
        workers: 1,
        coordination: 'independent',
        researchMode: 'skill',
        requestId: 'http-release-test',
      };
      await withoutBackend(async () => {
        const product = await (await fetch(base + '/api/product/status')).json();
        assert.equal(product.service.runtimeReady, true);
        const ready = await fetch(base + '/readyz');
        assert.equal(ready.status, product.service.writable ? 200 : 503);
        assert.equal((await ready.json()).nativeTeam, true);
        const invalid = await post('/api/runs', { ...draft, maxRunSeconds: 29 });
        assert.equal(invalid.status, 400);
        const retired = await post('/api/runs', { ...draft, workers: 2 });
        assert.equal(retired.status, 400);
        assert.equal((await retired.json()).code, 'math_legacy_collaboration_retired');
        const mismatch = await fetch(base + '/api/runs', {
          method: 'POST',
          headers: { ...headers, 'Idempotency-Key': 'different-id' },
          body: JSON.stringify(draft),
        });
        assert.equal(mismatch.status, 400);
        const pausedJobsSocket = path.join(path.dirname(backendSocket()), 'jobs.sock');
        const withoutJobs = async <T>(exercise: () => Promise<T>) => {
          fs.renameSync(pausedJobsSocket, pausedJobsSocket + '.paused');
          try {
            return await exercise();
          } finally {
            fs.renameSync(pausedJobsSocket + '.paused', pausedJobsSocket);
          }
        };
        const initial = await withoutJobs(() => post('/api/runs', draft));
        const body = await initial.json();
        assert.equal(initial.status, 201, JSON.stringify(body));
        assert.equal(body.run.nativeTeamCapacity, 4);
        assert.ok(!JSON.stringify(body).includes(draft.apiKey));
        const id = body.run.id;
        await waitUntil(() => fs.existsSync(jobsMode + '.' + id));
        // Docker runs under the supervisor, whose own parent must be the Rust listener.
        assert.equal(fs.readFileSync(jobsMode + '.' + id, 'utf8'), fs.realpathSync(binary));
        assert.equal(workerKey(id), digest(draft.apiKey));
        const observation = readingRun(id).observation!;
        observation.sequence = 1;
        Object.assign(observation.inspection.configuration, {
          researchMode: body.run.researchMode,
          researchSkill: {
            name: 'theoremos-research',
            digest: digest('active archive fixture skill'),
            loading: body.run.skillLoading,
          },
          researchDelegation: body.run.nativeTeamCapacity
            ? { mode: 'team', maxAgents: body.run.nativeTeamCapacity }
            : undefined,
        });
        const capture = jobsMode + '.' + id + '.capture';
        const frame = standaloneObservationFrame(observation);
        file(
          capture,
          JSON.stringify({
            id: 'capture',
            status: 'captured',
            observation: frame.observation,
            sourceBlobs: frame.sourceBlobs,
          }),
        );
        const liveRoute = '/api/runs/' + id;
        const archiveResponse = await withoutJobs(() => post(liveRoute + '/archive', {}));
        assert.equal(archiveResponse.status, 200, await archiveResponse.clone().text());
        assert.deepEqual(JSON.parse(fs.readFileSync(capture + '.requested', 'utf8')), { type: 'capture' });
        const { archive } = await archiveResponse.json();
        const downloaded = await result(base, liveRoute + '/archives/' + archive.id, headers);
        assert.equal(downloaded.status, 200);
        assert.deepEqual(downloaded.body.summary, archive);
        assert.equal(downloaded.body.run.status, 'running');
        assert.equal(downloaded.body.run.observation.sequence, observation.sequence);
        assert.equal(downloaded.body.observations[0].webRunId, id);
        assert.equal(
          downloaded.body.sourceBlobs[digest(observation.sources[0]!.source)],
          observation.sources[0]!.source,
        );
        const activeRun = await result(base, liveRoute, headers);
        assert.equal(activeRun.status, 200);
        assert.ok(activeRun.body.run.archives.some((summary: { id: string }) => summary.id === archive.id));

        await withoutJobs(async () => {
          const replay = await post('/api/runs', { ...draft, apiKey: '', saveKey: true });
          assert.equal(replay.status, 200);
          const saved = await replay.json();
          assert.equal(saved.run.id, id);
          assert.equal(saved.keySaveFailed, undefined);
          assert.deepEqual(saved.savedKeys, [{ providerId: 'sub2api', ending: '-key' }]);
          const { environment: _environment, ...legacyDraft } = draft;
          const legacyReplay = await post('/api/runs', { ...legacyDraft, apiKey: '' });
          assert.equal(legacyReplay.status, 200);
          assert.equal((await legacyReplay.json()).run.id, id);
          assert.equal((await post('/api/runs', { ...draft, task: 'different while offline' })).status, 409);
        });
        const again = await post('/api/runs', { ...draft, apiKey: 'other-disposable-key' });
        assert.equal(again.status, 200);
        assert.equal((await again.json()).run.id, id);
        const conflict = await post('/api/runs', { ...draft, task: 'changed' });
        assert.equal(conflict.status, 409);
        const budgetOrigin = { projectId: 'private-budget-fixture', runId: id };
        const budgetProjectFile = path.join(data, 'research', 'projects', budgetOrigin.projectId + '.json');
        file(
          budgetProjectFile,
          JSON.stringify({
            schema: 'theoremos.research-project.v1',
            owner: adminOwner,
            project: { id: budgetOrigin.projectId, visibility: 'private', members: [] },
            bindings: [{ runId: id, runOwner: adminOwner, exposure: 'members' }],
          }),
        );
        const budgetDraft = { ...draft, apiKey: '', requestId: 'queue-another', budgetOrigin };
        const changedSource = await post('/api/runs', { ...budgetDraft, source: draft.source + '\n-- different' });
        assert.equal(changedSource.status, 409);
        const budgetViewer = seededSessions[1]!;
        const foreignBudget = await fetch(base + '/api/runs', {
          method: 'POST',
          headers: { ...headers, Cookie: budgetViewer.cookie, 'X-CSRF-Token': budgetViewer.session.csrf },
          body: JSON.stringify({ ...budgetDraft, apiKey: draft.apiKey }),
        });
        assert.equal(foreignBudget.status, 404);
        const wrongDigest = { ...continuation, sourceDigest: '0'.repeat(64) };
        assert.equal((await post('/api/runs', { ...budgetDraft, continueFrom: wrongDigest })).status, 409);
        const { taskVersion: _taskVersion, ...legacySelection } = continuation;
        assert.equal((await post('/api/runs', { ...budgetDraft, continueFrom: legacySelection })).status, 404);
        assert.equal(
          (await post('/api/runs', { ...budgetDraft, continueFrom: { ...continuation, commit: 'abc' } })).status,
          409,
        );
        const waiting = await withoutJobs(() => post('/api/runs', { ...budgetDraft, continueFrom: continuation }));
        fs.unlinkSync(budgetProjectFile);
        assert.equal(waiting.status, 201);
        const queuedRun = (await waiting.json()).run;
        assert.deepEqual(queuedRun.budgetOrigin, budgetOrigin);
        assert.deepEqual(queuedRun.continueFrom, {
          ...continuation,
          file: savedFile,
          sourceDigest: blob,
          environmentDigest: savedEnvironment,
        });
        const second = queuedRun.id;
        assert.equal((await fetch(keyRoute, { method: 'DELETE', headers })).status, 200);
        const after = await post('/api/runs', { ...draft, requestId: 'queue-after-another' });
        assert.equal(after.status, 201);
        const lastQueuedRun = (await after.json()).run;
        const third = lastQueuedRun.id;
        const position = (position: number) => ({ position, ahead: position - 1, running: 1, slots: 1 });
        const readRun = async (id: string) => {
          const record = await result(base, '/api/runs/' + id, headers);
          if (record.status === 404) return;
          assert.equal(record.status, 200);
          return record.body.run;
        };
        await waitUntil(async () => {
          const [next, last] = await Promise.all([readRun(second), readRun(third)]);
          return next?.queue?.position === 1 && last?.queue?.position === 2;
        });
        assert.deepEqual((await readRun(second)).queue, position(1));
        assert.deepEqual((await readRun(third)).queue, position(2));
        const status = await result(base, '/api/admin/operations', headers);
        assert.equal(status.status, 200);
        assert.equal(status.body.ready, true);
        assert.deepEqual(status.body.queues.research, { running: 1, queued: 2, oldestQueuedAt: queuedRun.createdAt });
        for (const privateValue of [draft.apiKey, draft.source, id, second, third, admin.login])
          assert.ok(!JSON.stringify(status.body).includes(privateValue));

        const activeAttempt = jobsMode + '.' + id;
        const cleanupGate = activeAttempt + '.hold-cleanup';
        file(cleanupGate, '');
        try {
          const stopped = await withoutJobs(() => post('/api/runs/' + id + '/cancel', {}));
          assert.equal(stopped.status, 200);
          assert.equal((await stopped.json()).run.status, 'cancelled');
          await waitUntil(() => fs.existsSync(activeAttempt + '.removing'));
          assert.equal((await post('/api/runs/' + id + '/cancel', {})).status, 200);
          assert.deepEqual((await readRun(second)).queue, position(1));
          assert.deepEqual((await readRun(third)).queue, position(2));
          assert.deepEqual((await result(base, '/api/admin/operations', headers)).body.queues.research, {
            running: 1,
            queued: 2,
            oldestQueuedAt: queuedRun.createdAt,
          });
          assert.equal(fs.existsSync(jobsMode + '.' + second), false);
          assert.equal(fs.existsSync(jobsMode + '.' + third), false);
        } finally {
          fs.unlinkSync(cleanupGate);
        }

        await waitUntil(() => fs.existsSync(jobsMode + '.' + second));
        assert.equal(workerKey(second), digest(held));
        assert.equal(fs.readFileSync(jobsMode + '.' + second + '.continuation-sha256', 'utf8'), blob);
        assert.equal(fs.existsSync(jobsMode + '.' + third), false);
        await waitUntil(async () => (await readRun(third))?.queue?.position === 1);
        assert.deepEqual((await readRun(third)).queue, position(1));
        assert.deepEqual((await result(base, '/api/admin/operations', headers)).body.queues.research, {
          running: 1,
          queued: 1,
          oldestQueuedAt: lastQueuedRun.createdAt,
        });
        const queued = await post('/api/runs/' + third + '/cancel', {});
        assert.equal(queued.status, 200);
        assert.equal((await queued.json()).run.status, 'cancelled');
        assert.deepEqual((await result(base, '/api/admin/operations', headers)).body.queues.research, {
          running: 1,
          queued: 0,
        });
        const stopped = await post('/api/runs/' + second + '/cancel', {});
        assert.equal(stopped.status, 200);
        assert.equal((await stopped.json()).run.status, 'cancelled');
        const events = await result(base, '/api/runs/' + id + '/events', headers);
        assert.equal(events.body.events.filter((e: { type: string }) => e.type === 'cancelled').length, 1);
        assert.equal(fs.existsSync(jobsMode + '.' + third), false);
        assert.equal((await fetch(base + '/api/runs/' + id, { method: 'DELETE', headers })).status, 200);
        fs.renameSync(pausedJobsSocket, pausedJobsSocket + '.paused');
        try {
          assert.equal((await post('/api/runs', { ...draft, apiKey: '' })).status, 410);
        } finally {
          fs.renameSync(pausedJobsSocket + '.paused', pausedJobsSocket);
        }

        const reader = seededSessions[1]!;
        const memberHeaders = {
          Cookie: reader.cookie,
          'X-CSRF-Token': reader.session.csrf,
          'Content-Type': 'application/json',
        };
        const patch = (data: unknown, auth = headers) =>
          fetch(base + '/api/admin/accounts', { method: 'PATCH', headers: auth, body: JSON.stringify(data) });
        const memberDraft = await fetch(base + '/api/runs', {
          method: 'POST',
          headers: memberHeaders,
          body: JSON.stringify({ ...draft, requestId: 'member-suspension' }),
        });
        assert.equal(memberDraft.status, 201);
        const memberRun = (await memberDraft.json()).run.id;
        const replayWithoutKey = await fetch(base + '/api/runs', {
          method: 'POST',
          headers: memberHeaders,
          body: JSON.stringify({ ...draft, apiKey: '', requestId: 'member-suspension' }),
        });
        assert.equal(replayWithoutKey.status, 200);
        assert.equal((await replayWithoutKey.json()).run.id, memberRun);
        const update = { login: reader.login.toUpperCase(), suspended: true };
        assert.equal((await patch(update, memberHeaders)).status, 403);
        assert.equal((await patch(update, { ...headers, 'X-CSRF-Token': 'wrong' })).status, 403);
        assert.equal((await patch({ login: admin.login, suspended: true })).status, 400);
        assert.equal((await patch({ username: 'unknown-user', suspended: true })).status, 404);
        const memberStream = await fetch(base + '/api/runs/stream', {
          headers: memberHeaders,
          signal: AbortSignal.timeout(10000),
        });
        assert.equal(memberStream.status, 200);
        const updates = memberStream.body!.getReader();
        assert.equal((await updates.read()).done, false);
        const jobsSocket = path.join(path.dirname(backendSocket()), 'jobs.sock');
        fs.renameSync(jobsSocket, jobsSocket + '.paused');
        try {
          assert.equal((await patch(update)).status, 503);
          assert.equal((await result(base, '/api/runs', memberHeaders)).status, 401);
          assert.equal((await patch({ ...update, suspended: false })).status, 503);
          const pending = (await result(base, '/api/admin/overview', headers)).body.accounts.find(
            (a: { email?: string }) => a.email === reader.login,
          );
          assert.equal(pending.suspended, true);
        } finally {
          fs.renameSync(jobsSocket + '.paused', jobsSocket);
        }
        const suspended = await patch(update);
        assert.equal(suspended.status, 200);
        const view = await suspended.json();
        const member = view.accounts.find((a: { email?: string }) => a.email === reader.login);
        assert.equal(member.suspended, true);
        assert.equal(member.allowed, false);
        assert.deepEqual(view, (await result(base, '/api/admin/overview', headers)).body);
        assert.equal((await result(base, '/api/runs', memberHeaders)).status, 401);
        while (!(await updates.read()).done) {
          /* Drain observations emitted before revocation. */
        }
        assert.ok(!fs.existsSync(reader.sessionPath));
        const runRecord = authStore.getRun('account:' + reader.session.account.id, memberRun);
        assert.equal(runRecord?.status, 'cancelled');
        assert.equal((await result(base, '/api/runs', headers)).status, 200);

        fs.renameSync(jobsSocket, jobsSocket + '.paused');
        try {
          const resumed = await patch({ ...update, suspended: false });
          assert.equal(resumed.status, 200);
          assert.equal(
            (await resumed.json()).accounts.find((a: { email?: string }) => a.email === reader.login).allowed,
            true,
          );
        } finally {
          fs.renameSync(jobsSocket + '.paused', jobsSocket);
        }
        assert.equal((await result(base, '/api/runs', memberHeaders)).status, 401);
      });
    });
  } finally {
    fs.unlinkSync(jobsMode);
  }
  // Interrupt the real listener after the checker starts, then use the same durable store on restart.
  installChecker();
  const pause = path.join(dir, 'pause-check');
  let restartId = '',
    restartTask = '';
  await run('email', async base => {
    const admin = seededSessions[0]!;
    const headers = { Cookie: admin.cookie, 'X-CSRF-Token': admin.session.csrf, 'Content-Type': 'application/json' };
    const post = (route: string, payload: unknown) =>
      fetch(base + '/api/community/' + route, { method: 'POST', headers, body: JSON.stringify(payload) });
    const published = await post('tasks', { title: 'Restart check', environment: 'standard', statement: 'True' });
    assert.equal(published.status, 201);
    const { task } = await published.json();
    restartTask = task.id;
    file(pause, '');
    const admitted = await post('submissions', {
      taskId: task.id,
      source: 'import ' + task.module + '\n-- holdFixture\ntheorem solution : ' + task.module + '.Goal := by trivial\n',
    });
    assert.equal(admitted.status, 202);
    restartId = (await admitted.json()).submission.id;
    await waitUntil(() => fs.existsSync(pause + '.entered'));
    assert.equal(
      (await result(base, '/api/community/submissions/' + restartId, headers)).body.submission.status,
      'checking',
    );
  });
  fs.unlinkSync(pause);
  await run('email', async base => {
    const persisted = seededSessions[0]!;
    await waitUntil(
      async () =>
        (await result(base, '/api/community/submissions/' + restartId, { Cookie: persisted.cookie })).body.submission
          ?.status === 'accepted',
    );
    const detail = await result(base, '/api/community/tasks/' + restartTask);
    assert.equal(detail.body.task.submissions, 1);
    assert.equal(detail.body.task.solutionId, restartId);
    const overview = await result(base, '/api/community/overview');
    const events = (overview.body.activity as { kind: string; submissionId?: string }[]).filter(
      e => e.submissionId === restartId,
    );
    assert.deepEqual(events.map(e => e.kind).sort(), ['accepted', 'submitted']);
    const state = await result(base, '/api/session?runs', { Cookie: persisted.cookie });
    assert.equal(state.body.csrfToken, persisted.session.csrf);
    assert.equal(state.body.account.admin, true);
    for (let i = 0; i < 30; i++) assert.equal((await fetch(base + '/api/session')).status, 200);
    assert.equal((await fetch(base + '/api/session')).status, 429);
    assert.equal((await fetch(base + '/api/session', { headers: { Cookie: persisted.cookie } })).status, 200);
  });

  const deletionFixtures = [false, true].map((restart, index) => {
    const account = { id: 'delete-fixture-' + index, username: 'delete-fixture-' + index };
    const loginHash = digest(account.username);
    const ownerHash = digest('account:' + account.id);
    const ownerDir = path.join(data, 'owners', ownerHash);
    const accountPath = path.join(data, 'accounts', loginHash + '.json');
    const passwordPath = path.join(data, 'passwords', loginHash + '.json');
    const keyPath = path.join(data, 'keys', digest(account.id) + '.json');
    const token = 'b'.repeat(31) + index;
    const shareIndex = path.join(data, 'shares', digest(token) + '.json');
    const usagePath = path.join(data, 'usage', digest(account.id) + '.json');
    const runId = `30303030-3030-4030-8030-30303030303${index}`;
    const sessions = [index * 2 + 5, index * 2 + 6].map(digit => {
      const id = String(digit).repeat(64),
        csrf = 'e'.repeat(64);
      const filePath = path.join(data, 'sessions', digest(id) + '.json');
      file(filePath, JSON.stringify({ id, csrf, account, touchedAt: Date.now() }));
      return { filePath, headers: { Cookie: 'theoremos_session=' + id, 'X-CSRF-Token': csrf } };
    });
    file(accountPath, JSON.stringify({ ...account, createdAt: new Date().toISOString() }));
    file(passwordPath, JSON.stringify({ algorithm: 'scrypt', salt: '2'.repeat(32), digest: '2'.repeat(128) }));
    file(keyPath, JSON.stringify({ providers: {} }));
    file(shareIndex, JSON.stringify({ ownerDigest: ownerHash, runId }));
    file(path.join(ownerDir, 'runs', runId, 'share.json'), JSON.stringify({ token, snapshot: {} }));
    file(
      usagePath,
      JSON.stringify({
        schema: 'theorem-os.web-usage.v1',
        accountId: account.id,
        windowStart: Date.now(),
        windowEnd: Date.now() + 600000,
        counts: { runs: 1, formalizations: 0, explanations: 0 },
      }),
    );
    return {
      restart,
      account,
      accountPath,
      sessions,
      removed: [ownerDir, accountPath, passwordPath, keyPath, shareIndex, usagePath],
    };
  });
  const deleteRoute = '/api/auth/account';
  await run('email', async base => {
    await withoutBackend(async () => {
      for (const fixture of deletionFixtures) {
        const primary = fixture.sessions[0]!;
        const remove = (
          confirmation = fixture.account.username.toUpperCase(),
          csrf = primary.headers['X-CSRF-Token'],
        ) =>
          fetch(base + deleteRoute, {
            method: 'DELETE',
            headers: { ...primary.headers, 'X-CSRF-Token': csrf, 'Content-Type': 'application/json' },
            body: JSON.stringify({ username: ' ' + confirmation + ' ' }),
          });
        assert.equal((await remove('someone-else')).status, 400);
        assert.equal((await remove(undefined, 'wrong')).status, 403);
        const jobs = path.join(path.dirname(backendSocket()), 'jobs.sock');
        fs.renameSync(jobs, jobs + '.paused');
        try {
          assert.equal((await remove()).status, 503);
          assert.equal(JSON.parse(fs.readFileSync(fixture.accountPath, 'utf8')).deletionPending, true);
          assert.equal((await result(base, '/api/runs', primary.headers)).status, 401);
          assert.equal((await result(base, '/api/runs', fixture.sessions[1]!.headers)).status, 401);
          assert.ok(fs.existsSync(primary.filePath));
        } finally {
          fs.renameSync(jobs + '.paused', jobs);
        }
        if (!fixture.restart) {
          const deleted = await remove();
          assert.equal(deleted.status, 200, await deleted.clone().text());
          assert.deepEqual(await deleted.json(), { deleted: true });
          assert.equal(deleted.headers.getSetCookie().filter(cookie => cookie.includes('Max-Age=0')).length, 2);
          for (const record of [...fixture.removed, ...fixture.sessions.map(session => session.filePath)])
            assert.ok(!fs.existsSync(record), record);
        }
      }
    });
  });
  await run('email', async () => {
    const fixture = deletionFixtures[1]!;
    await waitUntil(() => !fs.existsSync(fixture.accountPath));
    for (const record of [...fixture.removed, ...fixture.sessions.map(session => session.filePath)])
      assert.ok(!fs.existsSync(record), record);
    const retained = fs.readdirSync(path.join(data, 'usage-retained'));
    assert.ok(retained.length >= deletionFixtures.length);
  });

  console.log(
    'Passed independent session issuance, renewal, logout, stream closure, community and share parity, and public pages' +
      (browserMode ? ', and browser navigation.' : '.'),
  );
} finally {
  fs.rmSync(dir, { recursive: true, force: true });
}
