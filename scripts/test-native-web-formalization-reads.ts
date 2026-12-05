import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { formalizationReport } from '../apps/web/formalizationReport';
import { formalizationDigest, type DirectFormalizationEvidence } from '../src/math/formalization';
import {
  formalizationAuditAspects,
  formalizationAuditBindings,
  formalizationAuditInput,
} from '../src/math/formalizationAudit';
import type { WebResearchBudget } from '../apps/web/formalizationTypes';
import { webDirectFormalizationEvidence, webFormalizationStatement } from '../tests/helpers/webFormalizationFixture';

const root = path.resolve(import.meta.dirname, '..');
const tmp = process.env.TMPDIR ?? '/data/lzh/default-storage/tmp';
const directory = fs.mkdtempSync(path.join(fs.existsSync(tmp) ? tmp : '/var/tmp', 'web-formalizations-'));
const data = path.join(directory, 'data');
const tools = path.join(directory, 'bin');
const sha = (value: string) => createHash('sha256').update(value).digest('hex');
const apiKey = 'disposable-fixture-key';
const manualOriginal = webFormalizationStatement + ' Review this candidate.';
const automaticOriginal = webFormalizationStatement + ' Continue to the proof.';
const interruptedOriginal = webFormalizationStatement + ' Interrupt the audit.';
const wrongEvidenceOriginal = webFormalizationStatement + ' Return evidence for another request.';
const proofImageMode = path.join(directory, 'proof-image-mode');
const probeStarted = path.join(directory, 'proof-image-probe-started');
const research: WebResearchBudget = { maxRunSeconds: 120, maxTurns: 7, maxTotalTokens: 20_000 };
const reservation = net.createServer();
reservation.listen(0, '127.0.0.1');
await once(reservation, 'listening');
const port = (reservation.address() as net.AddressInfo).port;
await new Promise<void>(resolve => reservation.close(() => resolve()));
const base = 'http://127.0.0.1:' + port;
fs.mkdirSync(tools);
fs.symlinkSync(process.execPath, path.join(tools, 'bun'));
fs.writeFileSync(
  path.join(tools, 'docker'),
  '#!' +
    process.execPath +
    '\n' +
    'import { webDirectFormalizationEvidence } from ' +
    JSON.stringify(new URL('../tests/helpers/webFormalizationFixture.ts', import.meta.url).href) +
    ';\n' +
    'const lifecycle = new Set(' +
    JSON.stringify([manualOriginal, automaticOriginal, interruptedOriginal, wrongEvidenceOriginal]) +
    ');\n' +
    String.raw`
import fs from "node:fs";
import path from "node:path";
import { createHash } from "node:crypto";

const action = process.argv[2];
if (action === "image") {
  const mode = path.join(process.env.TMPDIR, "proof-image-mode");
  if (fs.existsSync(mode)) {
    if (fs.readFileSync(mode, "utf8") === "unavailable") process.exit(1);
    fs.writeFileSync(path.join(process.env.TMPDIR, "proof-image-probe-started"), "");
    while (fs.existsSync(mode)) await Bun.sleep(20);
  }
  console.log("v1|v1|v1||v1|sha256:" + "a".repeat(64) + "|v3");
} else if (action === "create") {
  if (!["formalize-native", "run-native"].includes(process.argv.at(-1))) process.exit(1);
} else if (action === "start") {
  const input = JSON.parse(await Bun.stdin.text());
  const emit = message => console.log(JSON.stringify(message));
  if (input.input) {
    const { apiKey, ...proof } = input.input;
    const destination = path.join(process.env.TMPDIR, input.id + ".proof-request.json");
    fs.writeFileSync(destination + ".next", JSON.stringify({
      proof,
      keyDigest: createHash("sha256").update(apiKey).digest("hex"),
      evidence: input.formalization,
    }));
    fs.renameSync(destination + ".next", destination);
    emit({ type: "result", result: { status: "limit_reached", proof: "", report: {} } });
    process.exit(0);
  }
  if (input.apiKey !== "disposable-fixture-key") process.exit(1);
  if (input.operation === "audit") {
    emit({ type: "audit-progress", tokens: 17 });
    if (input.evidence.request.problemId !== input.id || input.evidence.request.statement !== input.original)
      process.exit(1);
    const result = path.join(process.env.TMPDIR, input.id + ".audit-message.json");
    const deadline = Date.now() + 20_000;
    while (!fs.existsSync(result) && Date.now() < deadline) await Bun.sleep(20);
    if (fs.existsSync(result)) emit(JSON.parse(fs.readFileSync(result, "utf8")));
  } else {
    emit({ type: "progress", progress: { phase: "generating", tokens: 4 } });
    emit({ type: "activity", activity: { type: "step", step: { step: "approved" } } });
    console.log('{"type":"progress","progress":{"phase":"generating","tokens":21.0}}');
    if (lifecycle.has(input.original)) {
      if (input.original.endsWith("another request.")) input.id = "11111111-2222-4333-8444-555555555555";
      emit({ type: "result", status: "approved", evidence: webDirectFormalizationEvidence(input) });
    } else {
      await Bun.sleep(20_000);
    }
  }
} else if (action !== "rm") {
  process.exit(1);
}
`,
  { mode: 0o700 },
);
let output = '';
function start() {
  const child = spawn(path.join(root, 'target/release/theoremos-web'), ['--compatibility'], {
    cwd: root,
    detached: true,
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
  child.stderr.on('data', chunk => (output += chunk));
  child.stdout.on('data', chunk => (output += chunk));
  return { child, closed: once(child, 'close') };
}
let server = start();
function backendSocket() {
  return path.join(
    directory,
    fs.readdirSync(directory).find(name => {
      return name.startsWith('theoremos-web-') && fs.existsSync(path.join(directory, name, 'backend.sock'));
    })!,
    'backend.sock',
  );
}
async function withoutBun<T>(test: () => Promise<T>): Promise<T> {
  const backend = backendSocket();
  const jobs = path.join(path.dirname(backend), 'jobs.sock');
  fs.renameSync(jobs, jobs + '.paused');
  fs.renameSync(backend, backend + '.paused');
  try {
    return await test();
  } finally {
    fs.renameSync(backend + '.paused', backend);
    fs.renameSync(jobs + '.paused', jobs);
  }
}
const route = '/api/formalizations';
const send = (url: string, config?: RequestInit) =>
  fetch(base + url, { ...config, signal: AbortSignal.timeout(5_000) });
async function until<T>(test: () => Promise<T | undefined>): Promise<T> {
  const end = Date.now() + 10_000;
  while (Date.now() < end && server.child.exitCode === null) {
    const value = await test();
    if (value !== undefined) return value;
    await delay(20);
  }
  throw new Error('Fixture server did not reach the expected state\n' + output);
}
function auditResult(evidence: DirectFormalizationEvidence) {
  const review = {
    verdict: 'approved',
    summary: 'The statement preserves the original claim.',
    checks: Object.fromEntries(formalizationAuditAspects.map(aspect => [aspect, true])),
    issues: [],
  };
  const at = '2026-01-01T00:00:00.001Z';
  return {
    schema: 'theorem-os.formalization-audit.v1',
    ...formalizationAuditBindings(evidence),
    model: evidence.request.model,
    effort: evidence.request.effort,
    review,
    startedAt: at,
    finishedAt: at,
    session: {
      threadId: 'fixture-audit-thread',
      turnId: 'fixture-audit-turn',
      status: 'completed',
      inputDigest: formalizationDigest(formalizationAuditInput(evidence)),
      outputDigest: formalizationDigest(review),
      usage: {},
    },
  };
}
async function bootstrap() {
  const response = await send('/api/session');
  assert.equal(response.status, 200);
  return { cookie: response.headers.get('set-cookie')!.split(';')[0]!, csrf: (await response.json()).csrfToken };
}
try {
  await until(async () => (await send('/healthz').catch(() => undefined))?.ok || undefined);
  const owner = await bootstrap();
  const other = await bootstrap();
  const headers = { Cookie: owner.cookie, 'X-CSRF-Token': owner.csrf, 'Content-Type': 'application/json' };
  const create = async (
    original: string,
    requestId?: string,
    workflow: {
      solve?: boolean;
      humanReview?: boolean;
      research?: WebResearchBudget;
      researchEffort?: 'low' | 'max';
    } = {},
  ) => {
    const response = await send(route, {
      method: 'POST',
      headers,
      body: JSON.stringify({ original, environment: 'standard', apiKey, requestId, ...workflow }),
    });
    assert.equal(response.status, 201, JSON.stringify(await response.clone().json()));
    return (await response.json()).formalization.id as string;
  };
  const running = await create(webFormalizationStatement);
  const queuedOriginal = webFormalizationStatement + ' Also record an equivalent statement.';
  const queued = await create(queuedOriginal, 'formalization-queue-replay');
  const evidence = webDirectFormalizationEvidence({
    id: randomUUID(),
    original: webFormalizationStatement,
    environment: 'standard',
    model: 'deepseek-flash',
    effort: 'high',
    apiKey,
    reviewMode: 'direct',
    provider: { id: 'sub2api', name: 'Test', baseUrl: 'http://host.docker.internal:8080/v1' },
    maxRunSeconds: 0,
    maxRounds: 0,
    maxPlanningRounds: 0,
    maxTotalTokens: 0,
    reviewers: 2,
  });
  const stableId = evidence.request.problemId;
  const sessionId = owner.cookie.slice(owner.cookie.indexOf('=') + 1);
  const ownerDigest = sha(sessionId);
  const taskDir = (id: string) => path.join(data, 'owners', ownerDigest, 'formalizations', id);
  const stable = taskDir(stableId);
  fs.mkdirSync(stable, { recursive: true });
  const evidenceFile = path.join(stable, 'evidence.json');
  const auditFile = path.join(stable, 'audit.json');
  const audit = auditResult(evidence);
  const backgroundReview = {
    status: 'approved',
    evidenceSha256: audit.evidenceSha256,
    sourceSha256: audit.sourceSha256,
    queuedAt: audit.finishedAt,
    result: audit,
  };
  fs.writeFileSync(evidenceFile, JSON.stringify(evidence));
  fs.writeFileSync(auditFile, JSON.stringify(audit));
  fs.writeFileSync(
    path.join(stable, 'record.json'),
    JSON.stringify({
      owner: sessionId,
      evidenceSha256: formalizationDigest(evidence),
      formalization: {
        id: stableId,
        environment: 'standard',
        model: 'deepseek-flash',
        effort: 'high',
        original: evidence.request.statement,
        contextProtocol: evidence.request.contextProtocol,
        reviewMode: 'direct',
        status: 'review',
        createdAt: '2026-01-01T00:00:00.001Z',
        updatedAt: '2026-01-01T00:00:00.001Z',
        maxRunSeconds: 0,
        maxRounds: 0,
        maxTotalTokens: 0,
        backgroundReview,
      },
    }),
  );
  const socket = backendSocket();
  function legacy(url: string) {
    return new Promise<unknown>((resolve, reject) => {
      const req = http.get(
        { socketPath: socket, path: url, headers: { ...headers, Host: new URL(base).host } },
        res => {
          let body = '';
          res.on('data', chunk => (body += chunk));
          res.on('end', () => {
            try {
              resolve(JSON.parse(body));
            } catch (error) {
              reject(error);
            }
          });
        },
      );
      req.on('error', reject);
    });
  }
  await until(async () => {
    const list = await (await send(route, { headers })).json();
    return (
      list.formalizations?.some(
        (row: { id: string; progress?: { tokens?: number } }) => row.id === running && row.progress?.tokens === 21,
      ) || undefined
    );
  });
  const urls = [route + '/' + running + '/activity', route + '/' + stableId];
  const expected = await Promise.all(urls.map(url => legacy(url)));
  fs.renameSync(socket, socket + '.paused');
  try {
    for (const [index, url] of urls.entries()) {
      const response = await send(url, { headers });
      assert.equal(response.status, 200, url);
      assert.deepEqual(await response.json(), expected[index], url);
    }
    const queuedRecord = await (await send(route + '/' + queued, { headers })).json();
    assert.deepEqual(queuedRecord.formalization.queue, { position: 1, ahead: 0, running: 1, slots: 1 });
    const listing = await (await send(route, { headers })).json();
    assert.equal(listing.formalizations.find((item: { id: string }) => item.id === running).progress.tokens, 21);
    const replayRequest = (original: string) =>
      send(route, {
        method: 'POST',
        headers,
        body: JSON.stringify({ original, environment: 'standard', requestId: 'formalization-queue-replay' }),
      });
    assert.equal((await replayRequest(queuedOriginal)).status, 200);
    assert.equal((await replayRequest(webFormalizationStatement)).status, 409);
    const cancel = (id: string) => send(route + '/' + id + '/cancel', { method: 'POST', headers });
    const remove = (id: string) => send(route + '/' + id, { method: 'DELETE', headers });
    assert.equal((await remove(queued)).status, 409);
    const cancelled = await cancel(queued);
    assert.equal(cancelled.status, 200);
    assert.equal((await cancelled.json()).formalization.status, 'cancelled');
    assert.equal((await remove(queued)).status, 200);
    assert.equal((await replayRequest(queuedOriginal)).status, 410);
    assert.equal((await cancel(running)).status, 200);
    const report = await (await send(route + '/' + stableId, { headers })).json();
    assert.deepEqual(report.formalization.report, { ...formalizationReport(evidence), backgroundReview });
    fs.writeFileSync(auditFile, '{}');
    const changedAudit = await (await send(route + '/' + stableId, { headers })).json();
    assert.equal(changedAudit.formalization.backgroundReview.status, 'error');
    assert.equal(changedAudit.formalization.backgroundReview.result, undefined);
    assert.equal((await send(route + '/' + running + '/activity?after=-1', { headers })).status, 400);
    assert.equal((await send(route + '/' + running + '/activity', { headers: { Cookie: other.cookie } })).status, 404);
    const otherList = await (await send(route, { headers: { Cookie: other.cookie } })).json();
    assert.deepEqual(otherList.formalizations, []);
    fs.writeFileSync(evidenceFile, JSON.stringify({ ...evidence, modelInvoked: false }));
    assert.equal((await send(route + '/' + stableId, { headers })).status, 409);
  } finally {
    fs.renameSync(socket + '.paused', socket);
  }
  const evidenceSha256 = formalizationDigest(evidence);
  const confirm = (digest: string, auth: Record<string, string> = headers, id = stableId) =>
    send(route + '/' + id + '/confirm', {
      method: 'POST',
      headers: auth,
      body: JSON.stringify({ evidenceSha256: digest }),
    });
  const proofDraft = {
    providerId: 'sub2api',
    apiKey,
    model: 'deepseek-flash',
    effort: 'high',
    environment: 'standard',
    task: 'Check this confirmed statement',
    source: evidence.candidate.source,
    formalizationId: stableId,
    requestId: 'confirmed-proof',
  };
  const submitProof = (draft: typeof proofDraft, auth = headers) =>
    send('/api/runs', { method: 'POST', headers: auth, body: JSON.stringify(draft) });
  assert.equal(
    (await confirm(evidenceSha256, { ...headers, Cookie: other.cookie, 'X-CSRF-Token': other.csrf })).status,
    404,
  );
  assert.equal((await confirm(evidenceSha256, { ...headers, 'X-CSRF-Token': 'wrong' })).status, 403);
  assert.equal((await confirm(evidenceSha256)).status, 409);
  fs.writeFileSync(evidenceFile, JSON.stringify(evidence));
  fs.writeFileSync(auditFile, JSON.stringify(audit));
  assert.equal((await submitProof(proofDraft)).status, 409);
  assert.equal((await confirm('0'.repeat(64))).status, 409);
  const confirmed = await confirm(evidenceSha256);
  assert.equal(confirmed.status, 200, JSON.stringify(await confirmed.clone().json()));
  const { formalization } = await confirmed.json();
  assert.equal(formalization.status, 'confirmed');
  assert.equal(formalization.confirmation, 'manual');
  assert.deepEqual(formalization.report, { ...formalizationReport(evidence), backgroundReview });
  const file = path.join(stable, 'record.json');
  const saved = JSON.parse(fs.readFileSync(file, 'utf8')).formalization;
  assert.equal(saved.confirmedAt, formalization.confirmedAt);
  assert.equal(saved.status, 'confirmed');
  assert.deepEqual(saved.backgroundReview, backgroundReview);
  assert.equal(saved.report, undefined);
  const replay = await confirm(evidenceSha256);
  assert.equal(replay.status, 200);
  assert.deepEqual(await replay.json(), { formalization });
  assert.equal(
    (await submitProof(proofDraft, { ...headers, Cookie: other.cookie, 'X-CSRF-Token': other.csrf })).status,
    404,
  );
  const changedProof = await submitProof({ ...proofDraft, source: proofDraft.source + '\n' });
  assert.equal(changedProof.status, 409);
  assert.match((await changedProof.json()).error, /Lean 原题或环境已改变/u);
  const createdProof = await submitProof(proofDraft);
  assert.equal(createdProof.status, 201, await createdProof.clone().text());
  const { run: boundRun } = await createdProof.json();
  assert.deepEqual(boundRun.formalization, {
    id: stableId,
    evidenceSha256,
    original: evidence.request.statement,
    confirmedAt: formalization.confirmedAt,
    confirmation: 'manual',
  });
  const proofReplay = await submitProof({ ...proofDraft, apiKey: '' });
  assert.equal(proofReplay.status, 200, await proofReplay.clone().text());
  assert.equal((await proofReplay.json()).run.id, boundRun.id);

  const proofRequest = async (id: string) => {
    const destination = path.join(directory, id + '.proof-request.json');
    return until(async () => {
      const response = await send('/api/runs/' + id, { headers });
      assert.equal(response.status, 200, await response.clone().text());
      const { run } = await response.json();
      assert.notEqual(run.status, 'error', JSON.stringify(run));
      if (run.status !== 'completed') return;
      assert.equal(run.result.status, 'limit_reached');
      return JSON.parse(fs.readFileSync(destination, 'utf8'));
    });
  };
  await proofRequest(boundRun.id);
  const checkHandoff = async (
    runId: string,
    evidence: DirectFormalizationEvidence,
    key: string,
    effort: 'low' | 'high' | 'max',
    budget: WebResearchBudget,
    humanReview: boolean,
  ) => {
    const { proof, evidence: frozen, keyDigest } = await proofRequest(runId);
    assert.deepEqual(frozen, evidence);
    assert.equal(keyDigest, sha(key));
    assert.equal(proof.formalizationId, evidence.request.problemId);
    assert.equal(proof.source, evidence.candidate.source);
    assert.equal(proof.environment, evidence.request.environment);
    assert.equal(proof.effort, effort);
    assert.equal(proof.nativeTeamCapacity, 4);
    assert.equal(proof.planApproval === true, humanReview);
    assert.deepEqual(
      { maxRunSeconds: proof.maxRunSeconds, maxTurns: proof.maxTurns, maxTotalTokens: proof.maxTotalTokens },
      budget,
    );
    const stored = path.join(data, 'owners', ownerDigest, 'runs', runId, 'run.json');
    assert.equal(JSON.parse(fs.readFileSync(stored, 'utf8')).nativeDispatch, true);
  };

  const read = async (id: string) => {
    const response = await send(route + '/' + id, { headers });
    assert.equal(response.status, 200, await response.clone().text());
    return (await response.json()).formalization;
  };
  const waitForAudit = (id: string) =>
    until(async () => {
      const row = await read(id);
      assert.notEqual(row.status, 'error', JSON.stringify(row));
      assert.notEqual(row.backgroundReview?.status, 'error', JSON.stringify(row));
      return row.backgroundReview?.status === 'running' && row.backgroundReview?.tokens === 17 ? row : undefined;
    });
  const finishAudit = (id: string, message: unknown) => {
    const destination = path.join(directory, id + '.audit-message.json');
    fs.writeFileSync(destination + '.next', JSON.stringify(message));
    fs.renameSync(destination + '.next', destination);
  };
  const wrong = await create(wrongEvidenceOriginal);
  await until(async () => ((await read(wrong)).status === 'error' ? true : undefined));
  assert.equal(fs.existsSync(path.join(taskDir(wrong), 'evidence.json')), false);

  const manual = await create(manualOriginal, undefined, {
    solve: true,
    humanReview: true,
    research,
    researchEffort: 'max',
  });
  const awaiting = await waitForAudit(manual);
  assert.equal(awaiting.status, 'review');
  const generated: DirectFormalizationEvidence = JSON.parse(
    fs.readFileSync(path.join(taskDir(manual), 'evidence.json'), 'utf8'),
  );
  const digest = formalizationDigest(generated);
  assert.equal(generated.request.problemId, manual);
  assert.equal(generated.request.statement, manualOriginal);
  assert.equal(awaiting.report.evidenceSha256, digest);
  assert.equal(awaiting.backgroundReview.evidenceSha256, digest);
  assert.equal(awaiting.backgroundReview.sourceSha256, generated.sourceSha256);
  const manualConfirmation = await confirm(digest, headers, manual);
  assert.equal(manualConfirmation.status, 200, await manualConfirmation.clone().text());
  const manualAt = (await manualConfirmation.json()).formalization.confirmedAt;
  assert.ok(manualAt);
  const generatedAudit = auditResult(generated);
  const retryKey = 'disposable-retry-key';
  const retry = (key = retryKey, id = manual) =>
    send(route + '/' + id + '/research', {
      method: 'POST',
      headers,
      body: JSON.stringify({ apiKey: key }),
    });
  const { reviewed, automatic, automaticRun } = await withoutBun(async () => {
    let pending: Promise<Response>;
    try {
      fs.writeFileSync(proofImageMode, 'unavailable');
      const failedHandoff = await retry();
      assert.equal(failedHandoff.status, 503, await failedHandoff.clone().text());
      assert.equal((await read(manual)).researchError, 'formalization_research_queue_failed');
      fs.writeFileSync(proofImageMode, 'hold');
      pending = retry();
      void pending.catch(() => undefined);
      await until(async () => fs.existsSync(probeStarted) || undefined);
      assert.equal((await retry()).status, 409);
      assert.equal((await send(route + '/' + manual, { method: 'DELETE', headers })).status, 409);
      finishAudit(manual, { type: 'audit-result', result: generatedAudit });
      const beforeHandoff = await until(async () => {
        const row = await read(manual);
        assert.notEqual(row.backgroundReview?.status, 'error', JSON.stringify(row));
        return row.backgroundReview?.status === 'approved' ? row : undefined;
      });
      assert.equal(beforeHandoff.runId, undefined);
    } finally {
      fs.rmSync(proofImageMode, { force: true });
    }
    const completed = await pending;
    assert.equal(completed.status, 200, await completed.clone().text());
    const reviewed = (await completed.json()).formalization;
    assert.equal(reviewed.confirmation, 'manual');
    assert.equal(reviewed.confirmedAt, manualAt);
    assert.equal(reviewed.researchError, undefined);
    assert.deepEqual(reviewed.report.backgroundReview.result, generatedAudit);
    await checkHandoff(reviewed.runId, generated, retryKey, 'max', research, true);
    const replay = await retry('');
    assert.equal(replay.status, 200, await replay.clone().text());
    assert.deepEqual(await replay.json(), { formalization: reviewed });

    const automatic = await create(automaticOriginal, undefined, { solve: true, researchEffort: 'low' });
    const whileAuditing = await waitForAudit(automatic);
    assert.equal(whileAuditing.confirmation, 'automatic');
    const automaticRun = await until(async () => (await read(automatic)).runId as string | undefined);
    const automaticEvidence: DirectFormalizationEvidence = JSON.parse(
      fs.readFileSync(path.join(taskDir(automatic), 'evidence.json'), 'utf8'),
    );
    await checkHandoff(
      automaticRun,
      automaticEvidence,
      apiKey,
      'low',
      { maxRunSeconds: 0, maxTurns: 0, maxTotalTokens: 0 },
      false,
    );
    finishAudit(automatic, { type: 'audit-error', reason: 'formalization_audit_token_limit' });
    return { reviewed, automatic, automaticRun };
  });
  const auditedFailure = await until(async () => {
    const row = await read(automatic);
    return row.backgroundReview?.status === 'error' ? row : undefined;
  });
  assert.equal(auditedFailure.confirmation, 'automatic');
  assert.equal(auditedFailure.runId, automaticRun);
  assert.equal(auditedFailure.report.backgroundReview.reason, 'formalization_audit_token_limit');

  const interrupted = await create(interruptedOriginal, undefined, { solve: true, humanReview: true });
  const beforeRestart = await waitForAudit(interrupted);
  // The process group contains only this fixture server and its disposable workers.
  process.kill(-server.child.pid!, 'SIGKILL');
  await server.closed;
  // Recreate a stop after the proof was saved and before the formalization linked to it.
  const manualRecord = path.join(taskDir(manual), 'record.json');
  const unlinked = JSON.parse(fs.readFileSync(manualRecord, 'utf8'));
  assert.equal(unlinked.formalization.runId, reviewed.runId);
  delete unlinked.formalization.runId;
  fs.writeFileSync(manualRecord, JSON.stringify(unlinked));
  const runs = path.join(data, 'owners', ownerDigest, 'runs');
  const savedRuns = fs.readdirSync(runs).sort();
  fs.rmSync(path.dirname(socket), { recursive: true, force: true });
  server = start();
  await until(async () => (await send('/healthz').catch(() => undefined))?.ok || undefined);
  const recovered = await read(interrupted);
  assert.equal(recovered.status, 'review');
  assert.equal(recovered.backgroundReview.status, 'interrupted');
  assert.equal(recovered.backgroundReview.reason, 'formalization_audit_interrupted');
  assert.equal(recovered.report.evidenceSha256, beforeRestart.report.evidenceSha256);
  assert.equal((await read(manual)).runId, undefined);
  assert.deepEqual(await read(automatic), auditedFailure);
  assert.equal((await confirm(recovered.report.evidenceSha256, headers, interrupted)).status, 200);
  await withoutBun(async () => {
    const relinked = await retry('');
    assert.equal(relinked.status, 200, await relinked.clone().text());
    const restored = (await relinked.json()).formalization;
    assert.equal(restored.runId, reviewed.runId);
    assert.equal(restored.confirmedAt, reviewed.confirmedAt);
    assert.equal(restored.researchError, undefined);
    assert.deepEqual(restored.report, reviewed.report);
    assert.deepEqual(fs.readdirSync(runs).sort(), savedRuns);

    assert.equal((await retry('', interrupted)).status, 400);
    const scheduled = await retry(retryKey, interrupted);
    assert.equal(scheduled.status, 200, await scheduled.clone().text());
    const { runId } = (await scheduled.json()).formalization;
    const interruptedEvidence: DirectFormalizationEvidence = JSON.parse(
      fs.readFileSync(path.join(taskDir(interrupted), 'evidence.json'), 'utf8'),
    );
    await checkHandoff(
      runId,
      interruptedEvidence,
      retryKey,
      'high',
      { maxRunSeconds: 0, maxTurns: 0, maxTotalTokens: 0 },
      true,
    );
    const response = await send('/api/runs/' + runId, { headers });
    assert.equal(response.status, 200, await response.clone().text());
    const { run } = await response.json();
    assert.equal(run.formalization.evidenceSha256, recovered.report.evidenceSha256);
  });
  console.log(
    'Rust formalization HTTP preserves queue state, evidence binding, confirmation during audit, proof handoff, and restart recovery.',
  );
} finally {
  server.child.kill('SIGTERM');
  await server.closed;
  fs.rmSync(directory, { recursive: true, force: true });
}
