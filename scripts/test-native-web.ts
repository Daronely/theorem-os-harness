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
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { chromium } from 'playwright';
import { canonicalMathJson } from '../src/math/mathRuntimeIo';
import { WebAuth } from '../apps/web/auth';
import { WebKnowledgeService } from '../apps/web/knowledgeService';
import { freezeModuleConfiguration } from '../apps/web/moduleRegistry';
import { WebStorage } from '../apps/web/storage';
import { WebKeyVault } from '../apps/web/keyVault';
import { verificationKit } from '../apps/web/verificationKit';
import type { WebRun } from '../apps/web/shared';
import { workbenchReturn } from '../apps/web/shared';
import { buildTheoremKnowledge } from '../src/solver/theoremKnowledge';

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
if (fs.existsSync(jobs) && action === 'image') {
  console.log('v1|v1|v1||v1|sha256:'+ 'a'.repeat(64));
} else if (fs.existsSync(jobs) && action === 'create' && process.argv.includes('--pids-limit=256') && !process.argv.includes('--network=none')){
  if (!process.argv.includes('--read-only')) process.exit(2);
} else if (action === 'create') {
  if (!process.argv.includes('--network=none') || !process.argv.includes('--read-only')) process.exit(2);
} else if (action === 'start') {
  const packet = JSON.parse(await Bun.stdin.text());
  if (fs.existsSync(jobs) && packet.input && typeof packet.id === 'string') {
    fs.writeFileSync(jobs+'.'+packet.id,'');
    while (fs.existsSync(jobs)) await Bun.sleep(20);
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
    const marker = packet.query.match(/THEOREMOS_CANDIDATE_TARGET_[0-9a-f]{32}/)[0];
    console.log(JSON.stringify({severity:'information',data:marker}));
  }
} else if (action !== 'rm') { process.exit(1); }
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
  email?: { smtpUrl: string; signup: 'open' },
) {
  const reservation = net.createServer();
  reservation.listen(0, '127.0.0.1');
  await once(reservation, 'listening');
  const port = (reservation.address() as net.AddressInfo).port;
  await new Promise<void>(resolve => reservation.close(() => resolve()));
  const base = 'http://127.0.0.1:' + port;
  const child = spawn(binary, mode === 'public' ? ['--public-only'] : [], {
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
            THEOREMOS_WEB_SMTP_URL: email?.smtpUrl ?? 'log:',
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
    assert.deepEqual(sessionBody, (await legacyRead(base, '/api/session?runs', { Cookie: cookie })).body);
    await withoutBackend(async () => {
      const next = await fetch(base + '/api/session?runs', { headers: { Cookie: cookie } });
      assert.deepEqual(await next.json(), sessionBody);
      assert.equal(next.headers.get('set-cookie'), session.headers.get('set-cookie'));
    });
    assert.equal(runtime.ready, false); // The isolated child PATH contains only Bun.
    const headers = { Cookie: cookie, 'X-CSRF-Token': csrfToken, 'Content-Type': 'application/json' };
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
        assert.deepEqual(await result(base, '/api/session?runs', headers), previousSession);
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
        const checker = path.join(path.dirname(backendSocket()), 'checker.sock');
        fs.renameSync(checker, checker + '.paused');
        try {
          assert.equal((await post('tasks', draft)).status, 503);
          assert.equal((await post('submissions', { taskId: 'T1', source: 'example' }, agent)).status, 503);
        } finally {
          fs.renameSync(checker + '.paused', checker);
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
          assert.equal(detail.task.submissions, 1);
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
  // Keep the transport's extended EHLO setting. Only the final message passes through Nodemailer.
  const envelope: string[] = [];
  const mailbox = net.createServer(async socket => {
    socket.write('220 local.test ready\r\n');
    let data = false;
    for await (const line of createInterface({ input: socket, crlfDelay: Infinity })) {
      envelope.push(line);
      if (line === 'QUIT') {
        socket.end('221 bye\r\n');
        break;
      }
      if (data && line !== '.') continue;
      data = line === 'DATA';
      socket.write(data ? '354 send message\r\n' : '250 OK\r\n');
    }
  });
  mailbox.listen(0, '127.0.0.1');
  await once(mailbox, 'listening');
  try {
    const smtpUrl = 'smtp://127.0.0.1:' + (mailbox.address() as net.AddressInfo).port + '?name=fixture.example.org';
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
        const socket = path.join(path.dirname(backendSocket()), 'jobs.sock');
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
          const delivery = await legacyRead(
            base,
            '/mail/code',
            { 'Content-Type': 'application/json' },
            JSON.stringify({ email: member.login, code: '104759' }),
            socket,
          );
          assert.deepEqual(delivery, { status: 200, body: { delivered: true } });
        });
        assert.ok(envelope.includes('EHLO fixture.example.org'));
        assert.ok(envelope.includes('RCPT TO:<reader@example.org>'));
        assert.ok(envelope.some(line => line.includes('104759')));
      },
      { smtpUrl, signup: 'open' },
    );
  } finally {
    await new Promise<void>(resolve => mailbox.close(() => resolve()));
  }
  const jobsMode = path.join(dir, 'jobs-mode');
  installChecker();
  file(jobsMode, '');
  try {
    await run('email', async base => {
      const admin = seededSessions[0]!;
      const headers = { Cookie: admin.cookie, 'X-CSRF-Token': admin.session.csrf, 'Content-Type': 'application/json' };
      const post = (route: string, data: unknown) =>
        fetch(base + route, { method: 'POST', headers, body: JSON.stringify(data) });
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
        const initial = await post('/api/runs', draft);
        const body = await initial.json();
        assert.equal(initial.status, 201, JSON.stringify(body));
        assert.ok(!JSON.stringify(body).includes(draft.apiKey));
        const id = body.run.id;
        await waitUntil(() => fs.existsSync(jobsMode + '.' + id));
        const again = await post('/api/runs', { ...draft, apiKey: 'other-disposable-key' });
        assert.equal(again.status, 200);
        assert.equal((await again.json()).run.id, id);
        const conflict = await post('/api/runs', { ...draft, task: 'changed' });
        assert.equal(conflict.status, 409);
        const waiting = await post('/api/runs', { ...draft, requestId: 'queue-another' });
        assert.equal(waiting.status, 201);
        const queuedRun = (await waiting.json()).run;
        const second = queuedRun.id;
        const status = await result(base, '/api/admin/operations', headers);
        assert.equal(status.status, 200);
        assert.equal(status.body.ready, true);
        assert.deepEqual(status.body.queues.research, { running: 1, queued: 1, oldestQueuedAt: queuedRun.createdAt });
        for (const privateValue of [draft.apiKey, draft.source, id, second, admin.login])
          assert.ok(!JSON.stringify(status.body).includes(privateValue));
        const queued = await post('/api/runs/' + second + '/cancel', {});
        assert.equal(queued.status, 200);
        assert.equal((await queued.json()).run.status, 'cancelled');
        assert.deepEqual((await result(base, '/api/admin/operations', headers)).body.queues.research, {
          running: 1,
          queued: 0,
        });
        const stopped = await post('/api/runs/' + id + '/cancel', {});
        assert.equal(stopped.status, 200);
        assert.equal((await stopped.json()).run.status, 'cancelled');
        assert.equal((await post('/api/runs/' + id + '/cancel', {})).status, 200);
        const events = await result(base, '/api/runs/' + id + '/events', headers);
        assert.equal(events.body.events.filter((e: { type: string }) => e.type === 'cancelled').length, 1);
        assert.equal(fs.existsSync(jobsMode + '.' + second), false);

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
  console.log(
    'Passed independent session issuance, renewal, logout, stream closure, community and share parity, and public pages' +
      (browserMode ? ', and browser navigation.' : '.'),
  );
} finally {
  fs.rmSync(dir, { recursive: true, force: true });
}
