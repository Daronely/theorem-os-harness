import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { once } from 'node:events';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { WebResearchProjects } from '../apps/web/researchProjects';
import { WebStorage } from '../apps/web/storage';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { readingRun } from '../tests/helpers/shareReadingFixture';

const checkout = path.resolve(import.meta.dirname, '..');
const preferred = process.env.TMPDIR || '/data/lzh/default-storage/tmp';
const directory = fs.mkdtempSync(
  path.join(fs.existsSync(preferred) ? preferred : os.tmpdir(), 'theoremos-candidate-submit-'),
);
const data = path.join(directory, 'data');
const binary = path.join(checkout, 'target/release');
const lean = process.env.THEOREMOS_TEST_CANDIDATE_LEAN;
const store = new WebStorage(data);
const projects = new WebResearchProjects(store);
const owner = 'a'.repeat(64);
const reader = 'b'.repeat(64);
let child: ChildProcess | undefined;
let closed: Promise<unknown> | undefined;

try {
  const calls = path.join(directory, 'calls');
  const pause = path.join(directory, 'pause');
  const helper = path.join(directory, 'lean-check-fixture');
  fs.writeFileSync(
    helper,
    '#!' +
      process.execPath +
      '\n' +
      `
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { spawnSync } from 'node:child_process';
import { createInterface } from 'node:readline';
assert.equal(process.argv[2], 'precheck');
const lines = createInterface({input:process.stdin})[Symbol.asyncIterator]();
const {environment, withFiles, payload} = JSON.parse((await lines.next()).value);
assert.equal(environment, 'standard');
assert.equal(withFiles, true);
const input = JSON.parse(payload);
const marker = input.query.match(/Lean.logInfo "(THEOREMOS_CANDIDATE_TARGET_[a-f0-9]+)"/)?.[1];
assert(marker);
console.log(JSON.stringify({kind:'created'}));
assert.equal((await lines.next()).value, 'start');
fs.appendFileSync(process.env.CANDIDATE_FIXTURE_CALLS, 'check\\n');
while (fs.existsSync(process.env.CANDIDATE_FIXTURE_PAUSE)) await Bun.sleep(15);
const lean = process.env.THEOREMOS_TEST_CANDIDATE_LEAN;
let result;
if (lean) {
  const work = fs.mkdtempSync(process.env.TMPDIR + '/lean-');
  const check = spawnSync(process.env.CANDIDATE_CHECK_BINARY, ['standard','files'], {
    cwd:work, input:payload, encoding:'utf8', env:{PATH:lean},
  });
  assert.equal(check.stderr, '', check.stderr);
  result = {output:check.stdout, exitCode:check.status, timedOut:false};
} else {
  result = {output:JSON.stringify({severity:'information',data:marker}),exitCode:0,timedOut:false};
}
console.log(JSON.stringify({kind:'value',value:result}));
lines.return();
process.stdin.destroy();
`,
    { mode: 0o700 },
  );
  for (const id of [owner, reader]) store.saveSession({ id, csrf: id, touchedAt: Date.now() });
  const run = readingRun();
  run.status = 'running';
  run.source = run.source.replace('  rfl\n', '  sorry\n').trim();
  run.observation!.sequence = 1;
  const baseSource = run.source + '\n';
  for (const row of run.observation!.sources) {
    row.source = baseSource;
    row.sourceDigest = mathDigest(baseSource);
  }
  const first = structuredClone(run.observation!);
  store.saveRun(owner, run);
  let project = projects.create(owner, {
    requestId: 'project',
    title: 'Candidate submissions',
    visibility: 'public',
    candidateDeliveryPolicy: 'reviewed',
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
    exposure: 'members',
  });
  const baseline = first.sources[0]!;
  const task = first.inspection.tasks[0]!;
  const target = {
    runId: run.id,
    statementVersionId: project.versions[0]!.id,
    observationRef: { sequence: first.sequence, stateDigest: first.snapshot.stateDigest },
    taskRef: { id: task.id, version: task.version },
  };
  const base = {
    commit: baseline.commit,
    sourceDigest: baseline.sourceDigest,
    environmentDigest: baseline.environmentDigest,
    file: baseline.file,
  };
  const candidate = {
    kind: 'proof-submission',
    requestId: 'candidate',
    text: 'Fixture candidate',
    target,
    base,
    source: baseSource.replace('  sorry', '  rfl'),
  };
  const listener = net.createServer().listen(0, '127.0.0.1');
  await once(listener, 'listening');
  const port = (listener.address() as net.AddressInfo).port;
  await new Promise<void>(resolve => listener.close(() => resolve()));
  const publicUrl = `http://127.0.0.1:${port}`;
  child = spawn(path.join(binary, 'theoremos-web'), ['--native-only'], {
    cwd: checkout,
    env: {
      PATH: '',
      TMPDIR: directory,
      THEOREMOS_WEB_DATA_ROOT: data,
      THEOREMOS_WEB_PUBLIC_URL: publicUrl,
      THEOREMOS_WEB_PORT: String(port),
      THEOREMOS_WEB_AUTH: 'none',
      THEOREMOS_WEB_DOCKER_HOST: helper,
      THEOREMOS_TEST_CANDIDATE_LEAN: lean,
      CANDIDATE_CHECK_BINARY: path.join(binary, 'theoremos-web-check'),
      CANDIDATE_FIXTURE_CALLS: calls,
      CANDIDATE_FIXTURE_PAUSE: pause,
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
  const url = `${publicUrl}/api/research/theorems/${project.id}`;
  const post = async (input: unknown, expected: number, actor = owner, route = 'feedback') => {
    const response = await fetch(`${url}/${route}`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', cookie: `theoremos_session=${actor}`, 'x-csrf-token': actor },
      body: JSON.stringify(input),
    });
    const body = (await response.json()) as {
      item: ReturnType<typeof projects.feedback>;
      feedback: ReturnType<typeof projects.feedback>;
    };
    assert.equal(response.status, expected, JSON.stringify(body));
    return body;
  };
  await post(candidate, 403, reader);
  await post({ ...candidate, visibility: 'public' }, 403);
  await post({ ...candidate, base: { ...base, commit: 'unknown' } }, 409);
  const [accepted, repeated] = await Promise.all([post(candidate, 201), post(candidate, 201)]);
  const firstCandidate = accepted.item;
  assert.deepEqual(repeated.item, firstCandidate);
  assert.equal(firstCandidate.proofCheck?.status, 'checked');
  assert.equal(firstCandidate.candidateDelivery?.status, 'awaiting-review');
  assert.equal(firstCandidate.delivery.status, 'not-sent');
  assert.equal(firstCandidate.decision.status, 'pending');
  assert.equal(fs.readFileSync(calls, 'utf8'), 'check\n');
  const receiptId = firstCandidate.proofCheck.receiptId;
  const receipt = store.getRecord<Record<string, unknown>>(['research', 'checks', `${receiptId}.json`])!;
  assert.equal(receiptId, mathDigest(canonicalMathJson(receipt)));
  assert.deepEqual(receipt.declaration, { name: task.theorem, expectedType: task.type });
  if (lean) assert.equal(receipt.remainingOriginalSorries, 1);
  assert.deepEqual(projects.feedback(owner, project.id, firstCandidate.id), firstCandidate);
  await post({ ...candidate, text: 'Changed request' }, 409);
  const invalid = await post(
    {
      ...candidate,
      requestId: 'invalid',
      source: candidate.source.replace('def duplicate (n : Nat) := n + n', 'def duplicate (n : Nat) := 0'),
    },
    201,
  );
  assert.equal(invalid.item.proofCheck?.status, 'failed');
  assert.equal(fs.readFileSync(calls, 'utf8'), 'check\n');

  fs.writeFileSync(pause, '');
  const racing = post({ ...candidate, requestId: 'racing-check' }, 201);
  const racingDeadline = Date.now() + 5000;
  while (fs.readFileSync(calls, 'utf8') !== 'check\ncheck\n') {
    assert(Date.now() < racingDeadline, 'Candidate checker never started');
    await delay(15);
  }
  const next = structuredClone(first);
  next.sequence = 2;
  next.snapshot.stateDigest = 'd'.repeat(64);
  next.inspection.tasks[0]!.version = 'next-version';
  next.sources[0]!.taskVersion = 'next-version';
  next.sources[0]!.commit = 'c'.repeat(40);
  run.observation = next;
  store.saveRun(owner, run);
  fs.unlinkSync(pause);
  assert.equal((await racing).item.proofCheck?.status, 'superseded');

  const nextTarget = {
    ...target,
    taskRef: { ...target.taskRef, version: 'next-version' },
    observationRef: { sequence: next.sequence, stateDigest: next.snapshot.stateDigest },
  };
  const continuation = {
    requestId: 'continue',
    kind: 'candidate',
    recordId: firstCandidate.id,
    action: 'continue',
    text: 'Keep the same proof at the new task version',
    expectedRevision: firstCandidate.revision,
    target: nextTarget,
    source: candidate.source,
  };
  const { feedback } = await post(continuation, 200, owner, 'work-continuations');
  assert.equal(feedback.proofCheck?.status, 'checked');
  assert.equal(feedback.candidateRevision?.parentFeedbackId, firstCandidate.id);
  assert.equal(projects.feedback(owner, project.id, firstCandidate.id).supersededBy, feedback.id);
  assert.deepEqual((await post(continuation, 200, owner, 'work-continuations')).feedback, feedback);
  assert.equal(fs.readFileSync(calls, 'utf8'), 'check\ncheck\ncheck\n');
  if (lean) {
    const goal = next.inspection.tasks[1]!;
    const stillAdmitted = await post(
      {
        ...candidate,
        requestId: 'inherited-axiom',
        target: { ...nextTarget, taskRef: { id: goal.id, version: goal.version } },
        source: baseSource.replace(/  sorry\n?$/u, '  exact duplicate_eq n\n'),
      },
      201,
    );
    assert.equal(stillAdmitted.item.proofCheck?.status, 'failed');
    assert.match(stillAdmitted.item.proofCheck.reason ?? '', /sorryAx/u);
  }
  console.log(
    `Native candidate submission, retries and stale task checks passed (${lean ? 'Lean' : 'worker fixture'})`,
  );
} finally {
  child?.kill();
  await closed;
  fs.rmSync(directory, { force: true, recursive: true });
}
