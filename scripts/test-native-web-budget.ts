import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomBytes, randomUUID } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import type { WebJobs } from '../apps/web/jobs';
import { WebKnowledgeService } from '../apps/web/knowledgeService';
import { WebResearchAssets } from '../apps/web/researchAssets';
import type { ResearchBudgetView } from '../apps/web/researchBudgetTypes';
import { WebResearchBudgets } from '../apps/web/researchBudgets';
import { WebResearchProblems } from '../apps/web/researchProblems';
import { WebResearchProjects } from '../apps/web/researchProjects';
import { WebResearchWorkspace } from '../apps/web/researchWorkspace';
import { WebStorage } from '../apps/web/storage';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { readingRun } from '../tests/helpers/shareReadingFixture';

const checkout = path.resolve(import.meta.dirname, '..');
const temporaryRoot = process.env.TMPDIR || '/data/lzh/default-storage/tmp';
const root = fs.mkdtempSync(path.join(fs.existsSync(temporaryRoot) ? temporaryRoot : os.tmpdir(), 'theoremos-budget-'));
const directory = path.join(root, 'data');
const storage = new WebStorage(directory);
const assets = new WebResearchAssets(storage);
const projects = new WebResearchProjects(storage);
const jobs = {
  list: (viewer: string) =>
    storage
      .loadRuns()
      .filter(item => item.owner === viewer)
      .map(item => item.run),
  get: (viewer: string, id: string) => storage.getRun(viewer, id),
} as WebJobs;
const workspace = new WebResearchWorkspace(storage, jobs, projects, assets, new WebKnowledgeService(storage));
const problems = new WebResearchProblems(storage, jobs, projects, workspace);
const budgets = new WebResearchBudgets(storage, problems, workspace);
const tools = path.join(root, 'bin');
fs.mkdirSync(tools);
fs.symlinkSync(process.execPath, path.join(tools, 'bun'));

function session() {
  const id = randomBytes(32).toString('hex');
  const csrf = randomBytes(32).toString('hex');
  storage.saveSession({ id, csrf, touchedAt: Date.now() });
  return { id, headers: { cookie: 'theoremos_session=' + id, 'x-csrf-token': csrf } };
}

async function exercise(mode: 'native' | 'compatibility') {
  const owner = session();
  const reader = session();
  const a = readingRun(randomUUID());
  const b = readingRun(randomUUID());
  for (const [i, run] of [a, b].entries()) {
    run.source = run.source.trim() + `\n-- budget fixture ${i}`;
    run.title = `Budget fixture ${i}`;
    run.providerId = 'sub2api';
    run.model = 'fixture-budget-model';
    run.createdAt = new Date(Date.UTC(2026, 0, i + 1)).toISOString();
    storage.saveRun(owner.id, run);
  }
  const selectedModel = { providerId: 'sub2api', model: 'fixture-budget-model' };
  workspace.saveRate(owner.id, { ...selectedModel, currency: 'USD', perMillion: 2.5, requestId: 'usd-rate' });
  workspace.saveRate(owner.id, {
    ...selectedModel,
    model: 'another',
    currency: 'CNY',
    perMillion: 1.2,
    requestId: 'cny-rate',
  });

  const reservation = net.createServer().listen(0, '127.0.0.1');
  await once(reservation, 'listening');
  const port = (reservation.address() as net.AddressInfo).port;
  await new Promise<void>(resolve => reservation.close(() => resolve()));
  const base = `http://127.0.0.1:${port}`;
  const temporary = fs.mkdtempSync(path.join(root, 'server-'));
  const service = spawn(
    path.join(checkout, 'target/release/theoremos-web'),
    mode === 'native' ? [] : ['--compatibility'],
    {
      cwd: checkout,
      env: {
        PATH: mode === 'native' ? '' : tools,
        TMPDIR: temporary,
        THEOREMOS_WEB_DATA_ROOT: directory,
        THEOREMOS_WEB_STATIC_ROOT: temporary,
        THEOREMOS_WEB_PUBLIC_URL: base,
        THEOREMOS_WEB_PORT: String(port),
        THEOREMOS_WEB_AUTH: 'none',
      },
      stdio: ['ignore', 'ignore', 'pipe'],
    },
  );
  const closed = once(service, 'close');
  let log = '';
  service.stderr.on('data', chunk => (log += chunk));
  let socket: string | undefined;
  try {
    const deadline = Date.now() + 10000;
    while (!log.includes('web listening')) {
      assert(service.exitCode === null && Date.now() < deadline, log);
      await delay(20);
    }
    if (mode === 'compatibility') {
      const subdir = fs.readdirSync(temporary).find(name => name.startsWith('theoremos-web-'))!;
      socket = path.join(temporary, subdir, 'backend.sock');
      fs.renameSync(socket, socket + '.offline');
    }

    const endpoint = (runId: string, link?: string, action = '') =>
      `${base}/api/research/workspace/problem/${runId}/budget${action}${link ? `?project=${link}` : ''}`;
    const send = (url: string, method = 'GET', data?: unknown, headers = owner.headers) =>
      fetch(url, { method, headers: { ...headers, 'content-type': 'application/json' }, body: JSON.stringify(data) });
    const item = async (response: Response): Promise<ResearchBudgetView> => {
      const body = await response.text();
      assert.equal(response.status, 200, `${response.url}: ${body}`);
      return JSON.parse(body).item;
    };
    const input = (requestId: string, amountLimit: number, expectedRevision = 0) => ({
      requestId,
      expectedRevision,
      currency: 'USD' as const,
      amountLimit,
      tokenLimit: 1500,
    });
    const aUrl = endpoint(a.id);
    assert.equal((await fetch(aUrl)).status, 401);
    assert.equal((await send(aUrl + '?tokens=1.5')).status, 400);
    assert.equal(
      (await send(aUrl, 'PUT', input('no-csrf', 1), { ...owner.headers, 'x-csrf-token': 'bad' })).status,
      403,
    );
    const aInput = input('source-a', 0.003);
    const seeded = budgets.save(owner.id, a.id, undefined, aInput);
    assert.deepEqual(await item(await send(aUrl, 'PUT', aInput)), seeded);
    const estimate = await item(await send(aUrl + '?tokens=0x400'));
    assert.deepEqual(estimate, budgets.view(owner.id, a.id, undefined, 1024));
    assert.equal(estimate.knownTokens, 1200);
    assert.equal(estimate.forecast.overTokens, true);
    assert.equal(estimate.forecast.overAmount, true);
    const model = { ...selectedModel, model: 'another' };
    const params = new URLSearchParams({ tokens: '50', provider: model.providerId, model: model.model });
    assert.deepEqual(await item(await send(`${aUrl}?${params}`)), budgets.view(owner.id, a.id, undefined, 50, model));

    let project = projects.create(owner.id, { requestId: 'project', title: 'Budget project', visibility: 'members' });
    project = projects.setMember(owner.id, project.id, projects.identity(reader.id), {
      requestId: 'member',
      expectedRevision: project.revision,
      role: 'reader',
    });
    const bind = (run: typeof a) => {
      project = projects.addVersion(owner.id, project.id, {
        requestId: `version-${run.id}`,
        expectedRevision: project.revision,
        statement: run.task,
        source: run.source,
        environment: run.environment,
      });
      project = projects.bindRun(owner.id, project.id, {
        requestId: `bind-${run.id}`,
        expectedRevision: project.revision,
        runId: run.id,
        statementVersionId: project.versions.at(-1)!.id,
      });
    };
    const bInput = input('source-b', 10.375);
    const created = await item(await send(endpoint(b.id), 'PUT', bInput));
    assert.deepEqual(budgets.save(owner.id, b.id, undefined, bInput), created);
    bind(a);
    const projectUrl = endpoint(a.id, project.id);
    const inherited = await item(await send(projectUrl));
    assert.deepEqual(inherited, budgets.view(owner.id, a.id, project.id));
    assert.equal(inherited.continuity?.status, 'inherited');
    assert.equal(
      storage.getRecord(['owners', mathDigest(owner.id), 'problem-budgets', `${inherited.plan.key}.json`]),
      undefined,
    );
    bind(b);
    const conflict = await item(await send(projectUrl));
    assert.deepEqual(conflict, budgets.view(owner.id, a.id, project.id));
    assert.equal(conflict.continuity?.status, 'conflict');
    assert.equal(conflict.continuity.sources.length, 2);
    const readerView = await item(await send(projectUrl, 'GET', undefined, reader.headers));
    assert.deepEqual(readerView, budgets.view(reader.id, a.id, project.id));
    assert.equal(readerView.continuity, undefined);
    assert.equal(readerView.plan.amountLimit, null);
    assert.equal((await send(projectUrl, 'PUT', input('with-conflict', 5))).status, 409);
    const resolve = {
      requestId: 'choose-a',
      expectedRevision: 0,
      sourceKey: seeded.plan.key,
      sourceRevision: seeded.plan.revision,
      sourcesDigest: conflict.continuity.digest,
    };
    const inherit = endpoint(a.id, project.id, '/inherit');
    assert.equal((await send(inherit)).status, 405);
    assert.equal((await send(inherit, 'POST', { ...resolve, sourceRevision: 99 })).status, 409);
    const replies = await Promise.all([send(inherit, 'POST', resolve), send(inherit, 'POST', resolve)]);
    const resolved = await item(replies[0]!);
    assert.deepEqual(await item(replies[1]!), resolved);
    assert.equal(resolved.continuity, undefined);
    assert.equal(resolved.plan.amountLimit, aInput.amountLimit);
    assert.deepEqual(budgets.inherit(owner.id, a.id, project.id, resolve), resolved);
    assert.equal((await send(inherit, 'POST', { ...resolve, sourceKey: null, sourceRevision: null })).status, 409);
    const updated = input('edit-project', 9.375, resolved.plan.revision);
    const saved = await item(await send(projectUrl, 'PUT', updated));
    assert.deepEqual(saved, budgets.save(owner.id, a.id, project.id, updated));
    assert.equal((await send(projectUrl, 'PUT', input('stale', 1, resolved.plan.revision))).status, 409);
    projects.setMember(owner.id, project.id, projects.identity(reader.id), {
      requestId: 'revoke',
      expectedRevision: project.revision,
      role: null,
    });
    assert.equal((await send(projectUrl, 'GET', undefined, reader.headers)).status, 404);
  } finally {
    if (socket) fs.renameSync(socket + '.offline', socket);
    service.kill('SIGTERM');
    await closed;
  }
}

try {
  await exercise('native');
  await exercise('compatibility');
  console.log('Private budget reads, forecasts, writes and conflict resolution match TypeScript in both hosted modes');
} finally {
  await assets.close();
  fs.rmSync(root, { recursive: true, force: true });
}
