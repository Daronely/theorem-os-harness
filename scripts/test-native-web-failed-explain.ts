import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash, randomBytes, randomUUID } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import { createServer } from 'node:https';
import net from 'node:net';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import type { WebObservation } from '../apps/web/collaboration';
import type { WebRun } from '../apps/web/shared';
import { WebStorage } from '../apps/web/storage';
import { nativeTlsFixture } from '../tests/helpers/nativeTlsFixture';

const root = path.resolve(import.meta.dirname, '..');
const temp = process.env.TMPDIR ?? '/data/lzh/default-storage/tmp';
const directory = fs.mkdtempSync(path.join(fs.existsSync(temp) ? temp : '/var/tmp', 'web-failed-explain-'));
const data = path.join(directory, 'data');
const bin = path.join(directory, 'bin');
const sha = (text: string) => createHash('sha256').update(text).digest('hex');
const apiKey = 'disposable-failed-explain-key';
const model = 'fixture-failed/model';
const taskId = 'helper';
const commit = 'a'.repeat(40);
const taskVersion = 'version-1';
const receiptId = 'reused-check-receipt';
const firstAt = Date.parse('2026-01-01T00:00:00.010Z');
const secondAt = firstAt + 1;
const objective = 'Prove the helper in the original plan.';
const laterObjective = 'A later plan revision with a different objective.';
const task = 'Check both directions of the fixture lemma.';
const problem = 'theorem fixture_zero_add (n : Nat) : 0 + n = n := by sorry';
const attempt = problem.replace('sorry', 'rfl');
const diagnostic = 'error: The first saved rfl attempt failed.';
const laterDiagnostic = 'error: The second saved tactic failed.';
const question = 'Why did this check fail?';
const previous = { question: 'What was attempted?', answer: 'An earlier answer kept by the browser.' };
const answer = 'The goal requires the zero-add lemma.';

const storage = new WebStorage(data);
const accounts = ['helper-owner@example.org', 'helper-reader@example.org'].map(email => {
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
    owner: 'account:' + account.id,
    email,
    headers: {
      Cookie: 'theoremos_session=' + session.id,
      'X-CSRF-Token': session.csrf,
      'Content-Type': 'application/json',
    },
  };
});
const [owner, other] = accounts;
const run: WebRun = {
  id: randomUUID(),
  title: 'Failed Lean check fixture',
  createdAt: new Date(firstAt - 1000).toISOString(),
  updatedAt: new Date(secondAt + 10).toISOString(),
  status: 'completed',
  phase: 'finished',
  providerId: 'fixture',
  model,
  effort: 'high',
  environment: 'standard',
  source: problem,
  task,
  maxTurns: 0,
  maxRunSeconds: 0,
  maxTotalTokens: 0,
  workers: 1,
  coordination: 'independent',
  events: [],
};

function observation(sequence: number, time: number, feedback?: string): WebObservation {
  const observedAt = new Date(time).toISOString();
  const snapshot = {
    schema: 'theoremos.run-observation.v1' as const,
    runId: 'solver-fixture',
    stateDigest: sha(String(sequence)),
    resultDigest: null,
  };
  const version = feedback ? taskVersion : 'version-2';
  const currentObjective = feedback ? objective : laterObjective;
  const source = { taskId, taskVersion, commit, sourceDigest: sha(attempt), environmentDigest: sha('environment') };
  return {
    schema: 'theorem-os.web-observation.v1',
    webRunId: run.id,
    solverRunId: snapshot.runId,
    sequence,
    observedAt,
    evidence: 'recorded-not-replayed',
    acceptance: 'not-assessed',
    snapshot,
    inspection: {
      schema: 'deepscientist.math.inspection.v1',
      runId: snapshot.runId,
      snapshot,
      evidence: 'recorded-not-replayed',
      phase: 'running',
      problem: { id: 'fixture', statement: problem, formalStatement: 'True', assumptions: [], targets: [] },
      configuration: {
        model,
        effort: 'high',
        workers: 1,
        coordination: 'independent',
        buildDigest: sha('build'),
        environmentDigest: source.environmentDigest,
      },
      turns: 1,
      planVersion: version,
      scheduling: {
        evidence: 'recorded-dispatch-state',
        observedWorkers: 0,
        working: 0,
        proofAssignments: 0,
        preparing: 0,
        stopping: 0,
        idle: 0,
        stopped: 0,
      },
      knowledge: {
        status: 'disabled',
        evidence: 'recorded-not-replayed',
        attribution: 'model-reported-origin',
        retrievalCoverage: 'unknown',
        droppedRetrievals: 0,
        retrievals: [],
        originalUses: [],
        uses: [],
      },
      tokenBudget: {},
      continuation: {},
      mathematics: {
        snapshot: {
          schema: 'theoremos.obligation-snapshot.v1',
          evidence: 'recorded-not-replayed',
          acceptance: 'not-assessed',
          digest: sha('obligations'),
          obligations: [],
          goals: [],
          blockers: [],
          routes: [],
          advisory: [],
        },
        recentChanges: [],
        retainedChangeLimit: 64,
      },
      progress: { checkedProofTasks: 0, conditionalProofTasks: 0, completedResearchTasks: 0, openProofTasks: [taskId] },
      groups: [],
      tasks: [
        {
          id: taskId,
          kind: 'lemma',
          objective: currentObjective,
          group: 'main',
          status: 'active',
          control: 'active',
          version,
          premises: [],
          plannedDependencies: [],
          attempts: sequence,
          proof: { status: 'failed', receiptIds: feedback ? [receiptId] : [], conditions: [] },
          parkedBy: [],
          parkedRoutes: {},
        },
      ],
      workers: [],
      statementReviews: [],
      edits: [],
    },
    plan: {
      schema: 'deepscientist.math.plan-edit.v1',
      baseVersion: version,
      tasks: [{ id: taskId, kind: 'lemma', objective: currentObjective, dependsOn: [], revision: feedback ? 0 : 1 }],
    },
    sources: feedback ? [{ ...source, file: 'Submission.lean', source: attempt, scope: 'owned-file' }] : [],
    checks: feedback
      ? [
          {
            ...source,
            id: receiptId,
            record: {
              passed: false,
              status: 'failed',
              theoremName: 'fixture_zero_add',
              checkedAt: time,
              stdoutPreview:
                'DEEPSCIENTIST_DECL_BEGIN_0123456789abcdef\n' + feedback + '\nDEEPSCIENTIST_DECL_END_0123456789abcdef',
            },
          },
        ]
      : [],
    guidance: [],
    coverage: { sources: 'recorded', checks: 'recorded' },
  };
}
storage.saveObservation(owner.owner, observation(1, firstAt, diagnostic));
storage.saveObservation(owner.owner, observation(2, secondAt, laterDiagnostic));
storage.saveRun(owner.owner, { ...run, observation: observation(3, secondAt + 10) });

const tls = nativeTlsFixture(directory);
let calls = 0;
let held = false;
let upstreamClosed = false;
let upstreamError: unknown;
const frame = (value: object) => 'data: ' + JSON.stringify(value) + '\n\n';
const gateway = createServer({ cert: fs.readFileSync(tls.cert), key: fs.readFileSync(tls.key) }, async (req, res) => {
  try {
    assert.equal(req.method, 'POST');
    assert.equal(req.url, '/failure/v1/responses');
    assert.equal(req.headers.authorization, 'Bearer ' + apiKey);
    const chunks: Buffer[] = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = JSON.parse(Buffer.concat(chunks).toString('utf8')) as {
      input: { role: string; content: { text: string }[] }[];
      model: string;
      store: boolean;
      stream: boolean;
      reasoning: { effort: string };
    };
    calls++;
    assert(calls <= 3, 'Unexpected extra Responses call');
    assert.equal(body.model, model);
    assert.equal(body.stream, true);
    assert.equal(body.store, false);
    assert.deepEqual(body.reasoning, { effort: 'low' });
    const context = body.input[0]?.content[0]?.text;
    assert(context);
    const second = calls === 3;
    for (const text of [problem, task, objective, attempt, second ? laterDiagnostic : diagnostic])
      assert(context.includes(text), text);
    for (const text of [laterObjective, second ? diagnostic : laterDiagnostic, 'DEEPSCIENTIST_DECL_'])
      assert(!context.includes(text), text);
    assert.deepEqual(
      body.input.map(item => item.role),
      ['user', 'assistant', 'user'],
    );
    assert(context.includes('Question: ' + previous.question));
    assert.equal(body.input[1]?.content[0]?.text, previous.answer);
    assert.equal(body.input[2]?.content[0]?.text, question);
    res.writeHead(200, { 'Content-Type': 'text/event-stream' });
    res.write(frame({ type: 'response.output_text.delta', delta: 'The goal requires' }));
    if (calls === 2) {
      res.once('close', () => (upstreamClosed = true));
      held = true;
      return;
    }
    res.end(
      frame({ type: 'response.output_text.delta', delta: ' the zero-add lemma.' }) +
        frame({
          type: 'response.completed',
          response: { status: 'completed', usage: { input_tokens: 500, output_tokens: 20, total_tokens: 520 } },
        }),
    );
  } catch (error) {
    upstreamError = error;
    res.writeHead(500).end();
  }
});
gateway.listen(0, '127.0.0.1');
await once(gateway, 'listening');
const upstream = 'https://127.0.0.1:' + (gateway.address() as net.AddressInfo).port;

fs.mkdirSync(bin);
fs.symlinkSync(process.execPath, path.join(bin, 'bun'));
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
    THEOREMOS_WEB_ALLOWLIST: accounts.map(account => account.email).join(','),
    THEOREMOS_WEB_PROVIDERS: JSON.stringify([
      { id: 'sub2api', name: 'Fixture default', baseUrl: upstream + '/default/v1' },
      { id: 'fixture', name: 'Fixture failed check', baseUrl: upstream + '/failure/v1' },
    ]),
  },
  stdio: ['ignore', 'pipe', 'pipe'],
});
const closed = once(child, 'close');
let log = '';
for (const stream of [child.stderr, child.stdout]) stream.on('data', chunk => (log += chunk));

async function until(check: () => Promise<boolean> | boolean, description: string) {
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline && child.exitCode === null) {
    if (upstreamError) throw upstreamError;
    if (await check()) return;
    await delay(25);
  }
  throw new Error(description + '\n' + log);
}
const route = '/api/runs/' + run.id + '/explain';
const selection = { taskId, taskVersion, commit, receiptId, question, turns: [previous], apiKey };
const selected = { ...selection, checkAt: firstAt };
function ask(body: object, headers = owner.headers, signal?: AbortSignal) {
  return fetch(base + route, {
    method: 'POST',
    headers,
    body: JSON.stringify(body),
    signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(8000)]) : AbortSignal.timeout(8000),
  });
}
async function expectStatus(response: Promise<Response>, status: number) {
  const result = await response;
  const body = await result.text();
  if (upstreamError) throw upstreamError;
  assert.equal(result.status, status, body);
  return body;
}
const abort = new AbortController();

try {
  await until(
    async () =>
      (await fetch(base + '/healthz', { signal: AbortSignal.timeout(1000) }).catch(() => undefined))?.ok === true,
    'Rust listener did not start',
  );
  const scratch = fs.readdirSync(directory).find(name => name.startsWith('theoremos-web-'));
  assert(scratch, 'Compatibility backend is missing');
  const socket = path.join(directory, scratch, 'backend.sock');
  fs.renameSync(socket, socket + '.paused');

  await expectStatus(ask(selected, { Cookie: '', 'X-CSRF-Token': '', 'Content-Type': 'application/json' }), 401);
  await expectStatus(ask(selected, other.headers), 404);
  await expectStatus(ask(selected, { ...owner.headers, 'X-CSRF-Token': 'invalid' }), 403);
  await expectStatus(ask({ ...selected, source: 'client-supplied proof contents' }), 400);
  await expectStatus(ask({ ...selected, receiptId: 'unknown-check' }), 404);
  await expectStatus(ask({ ...selected, taskVersion: 'version-2' }), 404);
  await expectStatus(ask({ ...selected, checkAt: firstAt - 1 }), 404);
  await expectStatus(ask(selection), 409);
  assert.equal(calls, 0);

  const expected = { answer, usage: { inputTokens: 500, outputTokens: 20, totalTokens: 520 } };
  assert.deepEqual(JSON.parse(await expectStatus(ask(selected), 200)), expected);
  const aborted = assert.rejects(ask(selected, owner.headers, abort.signal), { name: 'AbortError' });
  await until(() => held, 'Provider did not begin the held response');
  await expectStatus(ask({ ...selected, checkAt: secondAt }), 429);
  abort.abort();
  await aborted;
  await until(() => upstreamClosed, 'Browser abort did not close the upstream stream');
  assert.deepEqual(JSON.parse(await expectStatus(ask({ ...selected, checkAt: secondAt }), 200)), expected);
  assert.equal(calls, 3);
  console.log(
    'Rust failed-check explanations matched the selected historical receipt, retained usage, and stopped the upstream stream on browser abort.',
  );
} finally {
  abort.abort();
  gateway.closeAllConnections();
  gateway.close();
  child.kill();
  await closed;
  fs.rmSync(directory, { recursive: true, force: true });
}
