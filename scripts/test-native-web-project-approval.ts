import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { once } from 'node:events';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import type { WebJobs } from '../apps/web/jobs';
import { WebKnowledgeService } from '../apps/web/knowledgeService';
import { WebResearchApi } from '../apps/web/researchApi';
import type { WebRunner } from '../apps/web/runner';
import { WebStorage } from '../apps/web/storage';
import { readingRun } from '../tests/helpers/shareReadingFixture';

const checkout = path.resolve(import.meta.dirname, '..');
const preferred = process.env.TMPDIR || '/data/lzh/default-storage/tmp';
const directory = fs.mkdtempSync(
  path.join(fs.existsSync(preferred) ? preferred : os.tmpdir(), 'theoremos-project-approval-'),
);
const data = path.join(directory, 'data');
const store = new WebStorage(data);
const jobs = { get: (owner: string, id: string) => store.getRun(owner, id) } as WebJobs;
const api = new WebResearchApi(store, jobs, new WebKnowledgeService(store), {} as WebRunner);
const owner = 'a'.repeat(64);
const member = 'b'.repeat(64);
const outsider = 'c'.repeat(64);
let child: ChildProcess | undefined;
let closed: Promise<unknown> | undefined;
try {
  for (const id of [owner, member, outsider]) store.saveSession({ id, csrf: id, touchedAt: Date.now() });
  const helper = path.join(directory, 'supervisor');
  const dispatched = path.join(directory, 'dispatched.jsonl');
  fs.writeFileSync(
    helper,
    '#!' +
      process.execPath +
      '\n' +
      `
        import assert from 'node:assert/strict';
        import fs from 'node:fs';
        import { once } from 'node:events';
        import { createInterface } from 'node:readline';
        assert.deepEqual(process.argv.slice(2), ['command']);
        const [line] = await once(createInterface({ input: process.stdin }), 'line');
        const request = JSON.parse(line);
        assert.equal(request.command.type, 'plan-approval');
        fs.appendFileSync(${JSON.stringify(dispatched)}, line + '\\n');
        console.log(JSON.stringify({ kind: 'value', value: { ...request.command.approval, status: 'queued' } }));
        process.exit(0);
      `,
    { mode: 0o700 },
  );
  const listener = net.createServer().listen(0, '127.0.0.1');
  await once(listener, 'listening');
  const port = (listener.address() as net.AddressInfo).port;
  await new Promise<void>(resolve => listener.close(() => resolve()));
  const base = 'http://127.0.0.1:' + port;
  child = spawn(path.join(checkout, 'target/release/theoremos-web'), ['--native-only'], {
    cwd: checkout,
    env: {
      PATH: '',
      TMPDIR: directory,
      THEOREMOS_WEB_DATA_ROOT: data,
      THEOREMOS_WEB_STATIC_ROOT: directory,
      THEOREMOS_WEB_PUBLIC_URL: base,
      THEOREMOS_WEB_PORT: String(port),
      THEOREMOS_WEB_AUTH: 'none',
      THEOREMOS_WEB_DOCKER_HOST: helper,
    },
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  closed = once(child, 'close');
  let log = '';
  child.stderr!.on('data', chunk => (log += chunk));
  const deadline = Date.now() + 5000;
  while (!log.includes('web listening')) {
    assert(child.exitCode === null && Date.now() < deadline, log);
    await delay(15);
  }

  // Insert a running observation after startup recovery, with no actual worker.
  const planVersion = 'fixture-project-plan';
  const run = readingRun();
  run.source = run.source.trim();
  run.status = 'running';
  delete run.result;
  run.nativeTeamCapacity = 2;
  run.planApproval = true;
  const observed = run.observation!;
  observed.sequence = 1;
  observed.inspection.planVersion = planVersion;
  observed.inspection.planApproval = {
    required: true,
    status: 'pending',
    planVersion,
    leadRevising: false,
    rejections: [],
  };
  store.saveObservation(owner, observed);
  store.saveRun(owner, run);
  const { projects } = api;
  let project = projects.create(owner, {
    requestId: 'project',
    title: 'Project approval fixture',
    visibility: 'public',
  });
  project = projects.setMember(owner, project.id, projects.identity(member), {
    requestId: 'member',
    expectedRevision: project.revision,
    role: 'collaborator',
  });
  project = projects.addVersion(owner, project.id, {
    requestId: 'version',
    expectedRevision: project.revision,
    statement: run.task,
    source: run.source,
    environment: run.environment,
  });
  const statementVersionId = project.versions[0]!.id;
  project = projects.bindRun(owner, project.id, {
    requestId: 'bind',
    expectedRevision: project.revision,
    statementVersionId,
    runId: run.id,
    exposure: 'public',
    grants: { approve: true },
  });

  const projectUrl = `/api/research/theorems/${project.id}`;
  const runUrl = `${projectUrl}/runs/${run.id}`;
  const request = (
    route: string,
    actor: string,
    body?: unknown,
    csrf = actor,
    method = body === undefined ? 'GET' : 'POST',
  ) =>
    fetch(base + route, {
      method,
      headers: { 'Content-Type': 'application/json', Cookie: 'theoremos_session=' + actor, 'X-CSRF-Token': csrf },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(5000),
    });
  const read = async (response: Response, status: number) => {
    const body = await response.json();
    assert.equal(response.status, status, JSON.stringify(body));
    return body;
  };
  const approve = (actor: string, body: unknown) => request(runUrl + '/plan-approval', actor, body);
  const short = { id: 'approve-short', planVersion };
  const target = {
    runId: run.id,
    statementVersionId,
    observationRef: { sequence: observed.sequence, stateDigest: observed.snapshot.stateDigest },
  };
  const generic = {
    requestId: 'approve-feedback',
    kind: 'plan-approval',
    text: 'Approved the exact plan',
    target,
    planVersion,
  };
  await read(await approve(outsider, short), 403);
  await read(await request(runUrl + '/plan-approval', owner, short, 'wrong'), 403);
  const invalid = await read(await approve(owner, { ...short, extra: true }), 400);
  assert.equal(invalid.error, '研究请求格式无效。');
  await read(await approve(owner, { ...short, planVersion: 'obsolete' }), 409);
  await read(
    await request(projectUrl + '/feedback', member, {
      ...generic,
      target: { ...target, observationRef: { ...target.observationRef, stateDigest: '0'.repeat(64) } },
    }),
    409,
  );
  assert.equal(fs.existsSync(dispatched), false);

  const concurrent = await Promise.all([approve(owner, short), approve(owner, short)]);
  const [first, retry] = await Promise.all(concurrent.map(response => read(response, 200)));
  assert.deepEqual(retry, first);
  assert.equal(first.receipt.id, short.id);
  assert.equal(first.receipt.status, 'queued');
  assert.equal(first.feedback.delivery.status, 'queued');
  assert.equal(first.feedback.execution.status, 'not-started');
  assert.equal(first.feedback.decision.status, 'pending');
  assert.deepEqual(await read(await request(runUrl + '/commands/' + short.id, owner), 200), { receipt: first.receipt });

  const second = (await read(await request(projectUrl + '/feedback', member, generic), 201)).item;
  assert.equal(second.delivery.commandId, second.id);
  assert.notEqual(second.id, generic.requestId);
  assert.equal(second.delivery.status, 'queued');
  assert.deepEqual((await read(await request(projectUrl + '/feedback', member, generic), 201)).item, second);

  const approved = structuredClone(observed);
  approved.sequence = 2;
  approved.inspection.planApproval = {
    ...observed.inspection.planApproval!,
    status: 'approved',
    approvedId: first.feedback.id,
    approvedVersion: planVersion,
    approvedAt: Date.now(),
  };
  run.observation = approved;
  store.saveObservation(owner, approved);
  store.saveRun(owner, run);
  const accepted = await read(await approve(owner, short), 200);
  assert.equal(accepted.receipt.status, 'approved');
  assert.equal(accepted.receipt.observation.inspection.planApproval.approvedId, short.id);
  assert.equal(accepted.feedback.execution.status, 'completed');
  assert.equal(accepted.feedback.delivery.status, 'delivered');
  assert.equal(accepted.feedback.decision.status, 'pending');
  assert.deepEqual(projects.feedback(owner, project.id, accepted.feedback.id), accepted.feedback);
  assert.deepEqual(await read(await request(runUrl + '/commands/' + short.id, owner), 200), {
    receipt: accepted.receipt,
  });

  await read(
    await request(
      `${projectUrl}/members/${projects.identity(member)}`,
      owner,
      {
        requestId: 'revoke',
        expectedRevision: projects.detail(owner, project.id).revision,
        role: 'reader',
      },
      owner,
      'PUT',
    ),
    200,
  );
  await read(await request(projectUrl + '/feedback', member, generic), 403);
  const deliveries = fs
    .readFileSync(dispatched, 'utf8')
    .trim()
    .split('\n')
    .map(line => JSON.parse(line));
  assert.deepEqual(
    deliveries.map(entry => [entry.id, entry.command.approval.id]),
    [
      [run.id, first.feedback.id],
      [run.id, second.id],
    ],
  );
  console.log('Native project plan approvals preserve command identity, retry behavior and project permissions.');
} finally {
  if (child) child.kill('SIGTERM');
  await closed;
  await api.close();
  fs.rmSync(directory, { recursive: true, force: true });
}
