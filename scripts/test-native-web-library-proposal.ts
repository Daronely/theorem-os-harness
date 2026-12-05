import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { scryptSync } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { WebJobs } from '../apps/web/jobs';
import { WebResearchAssets } from '../apps/web/researchAssets';
import { WebResearchLibraryTrials } from '../apps/web/researchLibraryTrials';
import type { ResearchLibraryAttemptPreparation } from '../apps/web/researchLibraryTrialTypes';
import type { ResearchFeedback, ResearchProjectDetail } from '../apps/web/researchProjectTypes';
import { WebResearchProjects } from '../apps/web/researchProjects';
import type { WebRunner } from '../apps/web/runner';
import type { WebRun } from '../apps/web/shared';
import { WebStorage } from '../apps/web/storage';
import { getLeanTaskEnvironment } from '../src/math/leanTaskEnvironment';
import { LIBRARY_PACK_SCHEMA, libraryPackDigest, type LibraryPack } from '../src/math/libraryPacks';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { readingRun } from '../tests/helpers/shareReadingFixture';

const temp = process.env.TMPDIR || '/data/lzh/default-storage/tmp';
const root = fs.mkdtempSync(path.join(fs.existsSync(temp) ? temp : os.tmpdir(), 'tmos-library-proposal-'));
const tools = path.join(root, 'tools');
const data = path.join(root, 'data');
const captured = path.join(root, 'dispatched.json');
const source = 'theorem addition_fixture (n : Nat) : n + 0 = n := by sorry';
const moduleFile = 'Submission/Library/ProposalFixture.lean';
const moduleSource = 'theorem library_fixture (n : Nat) : n + 0 = n := Nat.add_zero n\n';
const commit = 'a'.repeat(40);
const environmentDigest = getLeanTaskEnvironment('standard').dependencyDigest;
const initialRun = readingRun('proposal-baseline');
const proofPath = 'Submission.lean';
const taskId = 'proposal-target';
const version = mathDigest('proposal-target-version');
const account = { id: 'proposal-owner', email: 'proposal-owner@example.org', createdAt: new Date().toISOString() };
const reviewer = { ...account, id: 'proposal-reviewer', email: 'proposal-reviewer@example.org' };
const owner = 'account:' + account.id;
const reviewerOwner = 'account:' + reviewer.id;
const password = 'disposable-library-proposal-fixture';
const salt = 'b'.repeat(32);

const observation = initialRun.observation!;
const task = observation.inspection.tasks[0]!;
initialRun.task = 'Prove the addition identity.';
initialRun.source = source;
initialRun.result = { status: 'incomplete', proof: source, report: { fixture: true } };
observation.inspection.configuration.environmentDigest = environmentDigest;
observation.inspection.problem.formalStatement = source;
observation.inspection.problem.targets = [{ theoremName: 'addition_fixture', proofPath }];
observation.inspection.tasks = [
  {
    ...task,
    id: taskId,
    version,
    kind: 'goal',
    theorem: 'addition_fixture',
    type: '(n : Nat) : n + 0 = n',
    plannedDependencies: [],
    premises: ['n : Nat'],
    proof: { status: 'open' },
  },
];
observation.plan!.tasks = [
  {
    id: taskId,
    theoremName: 'addition_fixture',
    proofPath,
    kind: 'goal',
    objective: 'Addition',
    dependsOn: [],
    revision: 0,
  },
];
const baseline = { commit, sourceDigest: mathDigest(source), environmentDigest, file: proofPath };
observation.sources = [{ taskId, taskVersion: version, ...baseline, source, scope: 'owned-file' }];
observation.checks = [];

async function until(check: () => boolean) {
  const deadline = Date.now() + 8000;
  while (!check()) {
    assert(Date.now() < deadline, 'Library proposal fixture did not reach the expected state');
    await delay(25);
  }
}

try {
  fs.mkdirSync(tools);
  fs.writeFileSync(
    path.join(tools, 'docker'),
    '#!/bin/sh\ntest "$1" = image && test "$2" = inspect || exit 1\n' +
      "printf '%s\\n' 'v1|v1|v1|v1|v1|sha256:" +
      'a'.repeat(64) +
      "|v4'\n",
    { mode: 0o700 },
  );
  fs.writeFileSync(
    path.join(tools, 'supervisor'),
    [
      '#!/usr/bin/python3',
      'import json, os, re, sys',
      'body = json.loads(sys.stdin.readline())',
      'if sys.argv[1:] == ["precheck"]:',
      '    payload = json.loads(body["payload"])',
      '    assert "exact library_fixture n" in payload["source"]',
      '    assert any("theorem library_fixture" in module["source"] for module in payload["modules"])',
      '    marker = re.search(r"THEOREMOS_CANDIDATE_TARGET_[0-9a-f]+", payload["query"]).group(0)',
      '    print(json.dumps({"kind": "created"}), flush=True)',
      '    assert sys.stdin.readline().strip() == "start"',
      '    output = json.dumps({"severity": "information", "data": marker})',
      '    print(json.dumps({"kind": "value", "value": {"output": output, "exitCode": 0, "timedOut": False}}), flush=True)',
      '    sys.exit(0)',
      'assert body["require_native"] is True',
      'request = body["request"]',
      'with open(os.environ["THEOREMOS_TEST_DISPATCHED"], "w") as marker:',
      '    json.dump({"id": request["id"], "source": request["input"]["source"], "configuration": request["researchConfiguration"], "hasOrigin": "libraryProposalOrigin" in request["input"]}, marker)',
      'assert sys.stdin.readline().strip() == "cancel"',
      '',
    ].join('\n'),
    { mode: 0o700 },
  );

  const storage = new WebStorage(data);
  const passwordRecord = {
    algorithm: 'scrypt',
    salt,
    digest: scryptSync(password, Buffer.from(salt, 'hex'), 64, { N: 32_768, maxmem: 64 * 1024 * 1024 }).toString('hex'),
  };
  for (const fixture of [account, reviewer]) {
    const file = mathDigest(fixture.email) + '.json';
    storage.saveRecord(['accounts', file], fixture);
    storage.saveRecord(['passwords', file], passwordRecord);
  }
  storage.saveRun(owner, initialRun);
  const projects = new WebResearchProjects(storage);
  let project = projects.create(owner, { requestId: 'project', title: 'Addition proposal', visibility: 'members' });
  project = projects.setMember(owner, project.id, projects.identity(reviewerOwner), {
    requestId: 'reviewer',
    expectedRevision: project.revision,
    role: 'collaborator',
  });
  project = projects.addVersion(owner, project.id, {
    requestId: 'original-statement',
    expectedRevision: project.revision,
    statement: 'Addition identity',
    assumptions: ['n : Nat'],
    source,
    environment: 'standard',
    environmentDigest,
  });
  const statement = project.versions[0]!;
  project = projects.bindRun(owner, project.id, {
    requestId: 'original-run',
    expectedRevision: project.revision,
    runId: initialRun.id,
    statementVersionId: statement.id,
    exposure: 'members',
    grants: { proof: true },
  });

  // Generate persisted evidence through the legacy writer using the isolated compiler fixture.
  const pack: LibraryPack = {
    schema: LIBRARY_PACK_SCHEMA,
    modules: [
      {
        file: moduleFile,
        source: moduleSource,
        origin: { kind: 'run' as const, runId: 'fixture-publication', commit, file: proofPath },
      },
    ],
  };
  const assets = new WebResearchAssets(storage, {
    identity: actor => projects.identity(actor),
    async resolveMathematics() {
      return {
        environment: 'standard',
        environmentDigest,
        declarations: [{ name: 'library_fixture', type: '(n : Nat) : n + 0 = n', file: moduleFile }],
        pack,
      };
    },
    async validateMathematics() {
      return { passed: true, receiptRefs: ['fixture-publication-check'] };
    },
  });
  const asset = assets.create(owner, {
    requestId: 'library',
    type: 'mathematics',
    name: 'Addition library',
    content: { source: { kind: 'run', runId: 'fixture-publication', commit } },
  });
  const publishing = await assets.publish(owner, asset.id, {
    requestId: 'publish',
    expectedRevision: asset.revision,
    version: 'v1',
    license: 'MIT',
    visibility: 'public',
  });
  const published = await assets.waitForPublication(owner, publishing.id);
  assert.equal(published.status, 'completed', published.reason);
  const release = assets.release(owner, asset.id, 'v1');
  const runner: WebRunner = {
    async readiness() {
      return { ready: true, message: 'Disposable library-check fixture' };
    },
    async run() {
      assert.fail('Legacy data preparation must not start a worker');
    },
    async check(input) {
      assert.equal(input.candidateTarget?.name, 'addition_fixture');
      assert.match(input.source, /exact library_fixture n/);
      return { exitCode: 0, timedOut: false, output: '', checkedTarget: input.candidateTarget.name };
    },
  };
  const jobs = new WebJobs(runner, { concurrency: 1, queueLimit: 1 }, { storage });
  const trials = new WebResearchLibraryTrials({ storage, projects, assets, jobs, runner });
  const target = trials
    .targets(owner, release.assetId, release.version)
    .find(target => target.ref.runId === initialRun.id && !target.ref.projectId);
  assert(target);
  const prepared = trials.prepare(owner, release.assetId, release.version, {
    requestId: 'trial',
    releaseDigest: release.digest,
    target: target.ref,
    declaration: 'library_fixture',
    proof: 'by\n  exact library_fixture n',
  });
  const trial = await trials.check(owner, prepared.id, {
    requestId: 'checked-trial',
    expectedDigest: prepared.digest,
    confirmed: true,
  });
  assert.equal(trial.status, 'passed');
  const attachment = trials.resolveCandidateAttachment(owner, project.id, trial.id, trial.digest, true);
  const feedbackTarget = {
    runId: initialRun.id,
    statementVersionId: statement.id,
    taskRef: { id: taskId, version },
    observationRef: { sequence: observation.sequence, stateDigest: observation.snapshot.stateDigest },
  };
  const feedback = projects.submitFeedback(
    owner,
    project.id,
    {
      requestId: 'proposal',
      kind: 'proof-submission',
      text: 'Apply the checked addition identity.',
      target: feedbackTarget,
      source: trial.source,
      base: baseline,
      libraryTrialId: trial.id,
      libraryTrialDigest: trial.digest,
      shareLibraryTrial: true,
    },
    { libraryTrial: attachment },
  );
  const candidateReceipt = {
    schema: 'theorem-os.research-candidate-check.v1',
    sourceDigest: mathDigest(trial.source),
    base: baseline,
    target: feedbackTarget,
    environment: 'standard',
    passed: true,
    diagnostics: [],
    declaration: attachment.candidateTarget,
    scope: 'task-declaration',
    remainingOriginalSorries: 0,
    dependencies: [],
    checkedAt: account.createdAt,
  };
  const receiptId = mathDigest(canonicalMathJson(candidateReceipt));
  storage.saveRecord(['research', 'checks', receiptId + '.json'], candidateReceipt, true);
  const checkedFeedback = projects.recordProofResult(owner, project.id, feedback.id, {
    status: 'checked',
    sourceDigest: mathDigest(trial.source),
    environmentDigest,
    receiptId,
  });
  const approved = projects.candidateDelivery(reviewerOwner, project.id, feedback.id, {
    requestId: 'approve-proposal',
    expectedRevision: checkedFeedback.revision,
    action: 'approve',
  });
  assert.equal(approved.candidateDelivery?.status, 'approved');
  const expected = trials.prepareAttempt(owner, project.id, feedback.id);
  await trials.close();
  await assets.close();
  await jobs.close();

  const reservation = net.createServer().listen(0, '127.0.0.1');
  await once(reservation, 'listening');
  const port = (reservation.address() as net.AddressInfo).port;
  await new Promise<void>(resolve => reservation.close(() => resolve()));
  const base = 'http://127.0.0.1:' + port;
  const env = {
    PATH: tools,
    TMPDIR: root,
    THEOREMOS_WEB_DATA_ROOT: data,
    THEOREMOS_WEB_PORT: String(port),
    THEOREMOS_WEB_PUBLIC_URL: base,
    THEOREMOS_WEB_AUTH: 'email',
    THEOREMOS_WEB_SMTP_URL: 'log:',
    THEOREMOS_WEB_ALLOWLIST: [account.email, reviewer.email].join(','),
    THEOREMOS_WEB_DOCKER_HOST: path.join(tools, 'supervisor'),
    THEOREMOS_TEST_DISPATCHED: captured,
  };
  execFileSync('/bin/sh', ['-c', '! command -v bun && ! command -v node'], { env });
  const service = spawn(path.resolve('target/release/theoremos-web'), ['--native-only'], {
    env,
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  const closed = once(service, 'exit');
  let log = '';
  service.stderr.on('data', chunk => (log += chunk));
  try {
    await until(() => log.includes('web listening'));
    const json = async <T>(response: Response, status = 200): Promise<T> => {
      const body = await response.text();
      assert.equal(response.status, status, response.url + ': ' + body);
      return JSON.parse(body);
    };
    const login = async (email: string) => {
      const anonymous = await fetch(base + '/api/session');
      const bootstrap = anonymous.headers.getSetCookie()[0]!.split(';')[0]!;
      const { csrfToken } = await json<{ csrfToken: string }>(anonymous);
      const signed = await fetch(base + '/api/auth/password/login', {
        method: 'POST',
        headers: { cookie: bootstrap, 'x-csrf-token': csrfToken, 'content-type': 'application/json' },
        body: JSON.stringify({ email, password }),
      });
      await json(signed);
      const cookie = signed.headers
        .getSetCookie()
        .find(item => item.startsWith('theoremos_session='))!
        .split(';')[0]!;
      const session = await json<{ csrfToken: string }>(await fetch(base + '/api/session', { headers: { cookie } }));
      return { cookie, 'x-csrf-token': session.csrfToken, 'content-type': 'application/json' };
    };
    const headers = await login(account.email);
    const reviewerHeaders = await login(reviewer.email);
    const projectRoute = base + '/api/research/theorems/' + project.id;
    const proposalRoute = projectRoute + '/library-proposals/' + feedback.id;
    const readProposal = () => fetch(proposalRoute + '/prepare', { headers });
    const getProject = async (actor = headers) =>
      (await json<{ item: ResearchProjectDetail }>(await fetch(projectRoute, { headers: actor }))).item;
    const post = (url: string, input: unknown, actor = headers) =>
      fetch(url, { method: 'POST', headers: actor, body: JSON.stringify(input) });

    assert.equal((await fetch(proposalRoute + '/prepare')).status, 404);
    const native = (await json<{ item: ResearchLibraryAttemptPreparation }>(await readProposal())).item;
    assert.deepEqual(native, expected);

    const candidateInput = {
      requestId: 'native-library-candidate',
      kind: 'proof-submission',
      text: 'Apply the checked addition identity.',
      target: feedbackTarget,
      source: trial.source,
      base: baseline,
      libraryTrialId: trial.id,
      libraryTrialDigest: trial.digest,
      shareLibraryTrial: true,
    };
    const feedbackRoute = projectRoute + '/feedback';
    assert.equal((await post(feedbackRoute, { ...candidateInput, shareLibraryTrial: false })).status, 403);
    assert.equal((await post(feedbackRoute, { ...candidateInput, libraryTrialDigest: 'f'.repeat(64) })).status, 409);
    const submitted = (await json<{ item: ResearchFeedback }>(await post(feedbackRoute, candidateInput), 201)).item;
    assert.equal(submitted.proofCheck?.status, 'checked');
    assert.equal(submitted.candidateDelivery?.status, 'awaiting-review');
    assert(submitted.payload && 'libraryTrial' in submitted.payload);
    assert.deepEqual(submitted.payload.libraryTrial, attachment);

    const projectFile = ['research', 'projects', project.id + '.json'];
    const approvedState = storage.getRecord<{ feedback: ResearchFeedback[] }>(projectFile)!;
    const changedState = structuredClone(approvedState);
    const changedFeedback = changedState.feedback.find(item => item.id === feedback.id)!;
    const candidate = changedFeedback.payload;
    assert(candidate && 'libraryTrial' in candidate && candidate.libraryTrial?.trial.check);
    candidate.libraryTrial.trial.check.receipt.checkedAt = '2000-01-01T00:00:00Z';
    storage.saveRecord(projectFile, changedState);
    assert.equal((await readProposal()).status, 409);
    storage.saveRecord(projectFile, approvedState);

    const before = await getProject();
    const origin = { projectId: project.id, feedbackId: feedback.id, trialDigest: trial.digest };
    const runInput = {
      requestId: 'private-library-attempt',
      source: native.source.trim() + '\n-- Personal continuation',
      task: native.task,
      environment: native.environment,
      researchSelection: native.selection,
      libraryProposalOrigin: origin,
      providerId: 'sub2api',
      apiKey: 'fixture-local-only',
      model: 'deepseek-flash',
      effort: 'high',
      coordination: 'independent',
      workers: 1,
      autoExplain: false,
    };
    assert.equal(
      (
        await post(base + '/api/runs', {
          ...runInput,
          libraryProposalOrigin: { ...origin, trialDigest: 'f'.repeat(64) },
        })
      ).status,
      409,
    );
    const launched = (await json<{ run: WebRun }>(await post(base + '/api/runs', runInput), 201)).run;
    assert.deepEqual(launched.libraryProposalOrigin, origin);
    assert.equal(launched.source, runInput.source);
    assert.deepEqual((await getProject()).runs, before.runs);
    assert.equal((await fetch(base + '/api/runs/' + launched.id, { headers: reviewerHeaders })).status, 404);
    await until(() => fs.existsSync(captured) && fs.statSync(captured).size > 0);
    const worker = JSON.parse(fs.readFileSync(captured, 'utf8'));
    assert.equal(worker.id, launched.id);
    assert.equal(worker.source, runInput.source);
    assert.equal(worker.hasOrigin, false);
    assert.equal(libraryPackDigest(worker.configuration.libraryPack), native.libraryPackDigest);
    await json(await post(base + '/api/runs/' + launched.id + '/cancel', {}));

    const attach = {
      requestId: 'attach-private-attempt',
      expectedRevision: before.revision,
      runId: launched.id,
      trialDigest: trial.digest,
      confirmed: true,
      createStatementVersion: true,
    };
    const attempts = proposalRoute + '/attempts';
    assert.equal((await post(attempts, { ...attach, confirmed: false })).status, 400);
    assert.equal((await post(attempts, { ...attach, createStatementVersion: false })).status, 409);
    assert.equal((await post(attempts, { ...attach, expectedRevision: before.revision - 1 })).status, 409);
    assert.equal((await post(attempts, attach, reviewerHeaders)).status, 404);
    const attached = (await json<{ item: ResearchProjectDetail }>(await post(attempts, attach))).item;
    assert.equal(attached.versions.length, before.versions.length + 1);
    assert.equal(attached.runs.length, before.runs.length + 1);
    const bound = attached.runs.find(binding => binding.runId === launched.id);
    assert(bound);
    assert.equal(bound.exposure, 'members');
    assert.deepEqual(bound.grants, { proof: false, guidance: false, edit: false, approve: false });
    assert.deepEqual(bound.libraryProposalOrigin, origin);
    const attachedVersion = attached.versions.find(version => version.id === bound.statementVersionId)!;
    assert.equal(attachedVersion.source, runInput.source);
    assert.equal(attachedVersion.statement, statement.statement);
    assert.deepEqual(attachedVersion.assumptions, statement.assumptions);
    assert.deepEqual(await json(await post(attempts, attach)), { item: attached });
    assert.deepEqual(await getProject(), projects.detail(owner, project.id));
    assert.equal(storage.getRun(owner, initialRun.id)?.source, source);
    console.log(
      'Rust workbench passed approved library proposal preparation, private launch, and idempotent attachment.',
    );
  } finally {
    service.kill('SIGTERM');
    assert.deepEqual(await closed, [0, null], log);
  }
} finally {
  fs.rmSync(root, { recursive: true, force: true });
}
