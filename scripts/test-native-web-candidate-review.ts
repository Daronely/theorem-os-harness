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
import type { ResearchCandidateReview } from '../apps/web/researchProjectTypes';
import type { WebRunner } from '../apps/web/runner';
import { WebStorage } from '../apps/web/storage';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { readingRun } from '../tests/helpers/shareReadingFixture';

const checkout = path.resolve(import.meta.dirname, '..');
const preferred = process.env.TMPDIR || '/data/lzh/default-storage/tmp';
const directory = fs.mkdtempSync(
  path.join(fs.existsSync(preferred) ? preferred : os.tmpdir(), 'theoremos-candidate-review-'),
);
const data = path.join(directory, 'data');
const store = new WebStorage(data);
const jobs = { get: (owner: string, id: string) => store.getRun(owner, id) } as WebJobs;
const api = new WebResearchApi(store, jobs, new WebKnowledgeService(store), {} as WebRunner);
const { projects } = api;
const owner = 'a'.repeat(64);
const reader = 'b'.repeat(64);
const outsider = 'c'.repeat(64);
let child: ChildProcess | undefined;
let closed: Promise<unknown> | undefined;
try {
  for (const id of [owner, reader, outsider]) store.saveSession({ id, csrf: id, touchedAt: Date.now() });
  const run = readingRun();
  run.source = run.source.trim();
  const original = structuredClone(run.observation!);
  original.sequence = 1;
  const baseline = original.sources[0]!;
  original.sources.unshift({ ...baseline, file: 'Wrong.lean' });
  store.saveObservation(owner, original);
  run.observation = structuredClone(original);
  run.observation.sequence = 2;
  run.observation.sources = [{ ...baseline, taskVersion: 'a-new-version', commit: 'b'.repeat(40) }];
  store.saveRun(owner, run);
  let project = projects.create(owner, {
    requestId: 'project',
    title: 'Candidate review fixture',
    visibility: 'public',
  });
  project = projects.setMember(owner, project.id, projects.identity(reader), {
    requestId: 'reader',
    expectedRevision: project.revision,
    role: 'reader',
  });
  project = projects.addVersion(owner, project.id, {
    requestId: 'version',
    expectedRevision: project.revision,
    statement: run.task,
    source: run.source,
    environment: run.environment,
  });
  project = projects.bindRun(owner, project.id, {
    requestId: 'bind',
    expectedRevision: project.revision,
    statementVersionId: project.versions[0]!.id,
    runId: run.id,
    exposure: 'public',
  });
  const target = {
    runId: run.id,
    statementVersionId: project.versions[0]!.id,
    taskRef: { id: baseline.taskId, version: baseline.taskVersion },
    observationRef: { sequence: original.sequence, stateDigest: original.snapshot.stateDigest },
  };
  const base = {
    commit: baseline.commit,
    sourceDigest: baseline.sourceDigest,
    environmentDigest: baseline.environmentDigest,
    file: baseline.file,
  };
  const source = baseline.source + '\n-- Submitted revision\n';
  const receipt = {
    schema: 'theorem-os.research-candidate-check.v1',
    sourceDigest: mathDigest(source),
    base,
    target,
    environment: run.environment,
    passed: true,
    diagnostics: [],
    scope: 'task-declaration',
    remainingOriginalSorries: 0,
    dependencies: [],
    checkedAt: run.createdAt,
  };
  const receiptId = mathDigest(canonicalMathJson(receipt));
  const receiptPath = (id: string) => ['research', 'checks', `${id}.json`];
  store.saveRecord(receiptPath(receiptId), receipt);
  const projectPath = ['research', 'projects', `${project.id}.json`];
  const raw = store.getRecord<{ feedback: unknown[] }>(projectPath)!;
  const feedback = {
    id: 'candidate',
    kind: 'proof-submission',
    target,
    visibility: 'public',
    payload: { source, base },
    proofCheck: { receiptId },
  };
  raw.feedback = [feedback];
  store.saveRecord(projectPath, raw);

  const listener = net.createServer().listen(0, '127.0.0.1');
  await once(listener, 'listening');
  const port = (listener.address() as net.AddressInfo).port;
  await new Promise<void>(resolve => listener.close(() => resolve()));
  const publicUrl = `http://127.0.0.1:${port}`;
  child = spawn(path.join(checkout, 'target/release/theoremos-web'), ['--native-only'], {
    cwd: checkout,
    env: {
      PATH: '',
      TMPDIR: directory,
      THEOREMOS_WEB_DATA_ROOT: data,
      THEOREMOS_WEB_PUBLIC_URL: publicUrl,
      THEOREMOS_WEB_PORT: String(port),
      THEOREMOS_WEB_AUTH: 'none',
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
  const url = new URL(`/api/research/theorems/${project.id}/feedback/${feedback.id}/candidate-review`, publicUrl);
  const get = (id?: string) => fetch(url, { headers: id ? { cookie: `theoremos_session=${id}` } : {} });
  const compare = async (id: string) => {
    const expected = await api.handle(
      url,
      'GET',
      id,
      async () => assert.fail('Unexpected request body'),
      () => {},
    );
    const response = await get(id);
    const body = (await response.json()) as { item: ResearchCandidateReview };
    assert.equal(response.status, 200, JSON.stringify(body));
    assert.deepEqual(body, expected.body);
    return body.item;
  };
  const review = await compare(owner);
  assert.equal(review.baseline?.source, baseline.source);
  assert.equal(review.check?.receiptId, receiptId);
  assert.deepEqual(await compare(reader), review);
  assert.equal((await get()).status, 403);
  assert.equal((await get(outsider)).status, 403);

  // A receipt that still has the correct file name must authenticate its contents and target.
  const unrelated = { ...receipt, target: { ...target, taskRef: { id: baseline.taskId, version: 'a-new-version' } } };
  store.saveRecord(receiptPath(receiptId), unrelated);
  assert.equal((await compare(owner)).check, null);
  const unrelatedId = mathDigest(canonicalMathJson(unrelated));
  store.saveRecord(receiptPath(unrelatedId), unrelated);
  feedback.proofCheck.receiptId = unrelatedId;
  store.saveRecord(projectPath, raw);
  assert.equal((await compare(owner)).check, null);
  feedback.visibility = 'members';
  store.saveRecord(projectPath, raw);
  assert.equal((await get(outsider)).status, 404);
  console.log(
    'Native candidate review matches TypeScript for historical sources, independent check identity and visibility',
  );
} finally {
  if (child) child.kill('SIGTERM');
  await closed;
  await api.close();
  fs.rmSync(directory, { recursive: true, force: true });
}
