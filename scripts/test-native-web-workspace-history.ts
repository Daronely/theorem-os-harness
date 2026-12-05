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
import { WebKnowledgeService } from '../apps/web/knowledgeService';
import { WebResearchApi } from '../apps/web/researchApi';
import { WebResearchAssets } from '../apps/web/researchAssets';
import type { ResearchIssue } from '../apps/web/researchCollaborationTypes';
import { researchHistoryRecords } from '../apps/web/researchHistory';
import type { ResearchStageConclusion } from '../apps/web/researchProblemTypes';
import { WebResearchProblems } from '../apps/web/researchProblems';
import { startResearchProject } from '../apps/web/researchProjectStart';
import type { ResearchFeedback, ResearchProjectDetail } from '../apps/web/researchProjectTypes';
import { WebResearchProjects } from '../apps/web/researchProjects';
import { WebResearchWorkspace } from '../apps/web/researchWorkspace';
import type { ResearchSearchKind } from '../apps/web/researchWorkspaceTypes';
import type { WebRunner } from '../apps/web/runner';
import { shareSnapshot } from '../apps/web/share';
import { WebStorage } from '../apps/web/storage';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { buildTheoremKnowledge } from '../src/solver/theoremKnowledge';
import { readingEnvironment, readingRun } from '../tests/helpers/shareReadingFixture';

const temp = process.env.TMPDIR || '/data/lzh/default-storage/tmp';
const root = fs.mkdtempSync(path.join(fs.existsSync(temp) ? temp : os.tmpdir(), 'tmos-history-'));
const storage = new WebStorage(path.join(root, 'data'));
const projects = new WebResearchProjects(storage);
const assets = new WebResearchAssets(storage);
const owner = 'account:history-owner';
const reader = 'account:history-reader';
const password = 'disposable-history-password';
const salt = 'b'.repeat(32);
const accounts = [owner, reader].map(identity => ({
  id: identity.slice('account:'.length),
  email: identity.slice('account:'.length) + '@example.org',
  createdAt: new Date().toISOString(),
}));
const run = readingRun();
run.source = run.source.trim();
const alternate = readingRun('dddddddd-1111-4111-8111-111111111111');
alternate.source = run.source;
alternate.title = 'Earlier attempt that reached its budget';
alternate.createdAt = '2025-12-08T00:00:00.000Z';
alternate.finishedAt = '2025-12-08T00:15:00.000Z';
alternate.updatedAt = alternate.finishedAt;
alternate.status = 'completed';
alternate.maxRunSeconds = 900;
alternate.result = { status: 'limit_reached', proof: '', report: {} };
alternate.observation!.inspection.configuration.environmentDigest = readingEnvironment;
alternate.observation!.inspection.tasks = [];
alternate.observation!.checks = [];
alternate.observation!.sources = [];
alternate.observation!.plan = null;

try {
  const digest = scryptSync(password, Buffer.from(salt, 'hex'), 64, { N: 32_768, maxmem: 64 * 1024 * 1024 });
  for (const account of accounts) {
    const file = `${mathDigest(account.email)}.json`;
    storage.saveRecord(['accounts', file], account);
    storage.saveRecord(['passwords', file], { algorithm: 'scrypt', salt, digest: digest.toString('hex') });
  }

  const old = run.observation!;
  old.sequence = 1;
  old.inspection.configuration.environmentDigest = readingEnvironment;
  old.inspection.planVersion = 'approved-plan';
  old.inspection.planApproval = {
    required: true,
    status: 'approved',
    approvedId: 'approval-fixture',
    approvedVersion: 'approved-plan',
    leadRevising: false,
    rejections: [],
  };
  old.inspection.edits = [
    {
      id: 'plan-edit',
      status: 'applied',
      reason: '先核对前提',
      baseVersion: 'old-plan',
      planVersion: 'approved-plan',
      affectedTasks: ['normalization'],
    },
  ];
  old.guidance = [
    {
      id: 'history-guidance',
      recipient: { kind: 'task', id: 'normalization' },
      taskRef: { id: 'normalization', version: mathDigest('normalization') },
      text: '核对归一化 $n+n$ 的类型',
      observationRef: { sequence: old.sequence, stateDigest: old.snapshot.stateDigest },
      status: 'delivered',
      createdAt: run.createdAt,
      updatedAt: run.updatedAt,
    },
  ];
  storage.saveRun(owner, run);
  const current = (run.observation = structuredClone(old));
  current.sequence = 2;
  current.snapshot.stateDigest = mathDigest('later-state');
  current.guidance = [];
  current.inspection.planVersion = 'later-plan';
  current.inspection.edits = [
    { id: 'command-edit', status: 'applied', baseVersion: 'approved-plan', planVersion: 'later-plan' },
  ];
  delete current.inspection.planApproval;
  current.history = [structuredClone(old.inspection.tasks[0]!)];
  const task = current.inspection.tasks[0]!;
  task.version = 'later-task-version';
  const invalid = current.sources[0]!;
  invalid.taskVersion = task.version;
  invalid.sourceDigest = mathDigest('the frozen source that is missing');
  task.proof.sourceDigest = invalid.sourceDigest;
  // An old inline observation can retain a matching identity with different bytes.
  const recordPath = ['owners', mathDigest(owner), 'runs', run.id, 'observations', '2.json'];
  storage.saveRecord(recordPath, current);
  storage.saveRun(owner, run);
  storage.saveRun(owner, alternate);
  const commandFrame = structuredClone(current);
  commandFrame.sequence = 3;
  commandFrame.snapshot.stateDigest = mathDigest('recorded command state');
  commandFrame.inspection.tasks[0]!.objective = 'Command saved a later version of this objective';
  storage.saveCommand(owner, run.id, 'command-edit', {
    id: 'command-edit',
    status: 'applied',
    planVersion: 'later-plan',
    affectedTaskIds: ['normalization'],
    observation: commandFrame,
  });

  let project = projects.create(owner, { requestId: 'project', title: '历史研究项目', visibility: 'members' });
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
    environmentDigest: readingEnvironment,
  });
  project = projects.bindRun(owner, project.id, {
    requestId: 'bind',
    expectedRevision: project.revision,
    runId: run.id,
    statementVersionId: project.versions[0]!.id,
  });
  project = projects.bindRun(owner, project.id, {
    requestId: 'bind-prior-run',
    expectedRevision: project.revision,
    runId: alternate.id,
    statementVersionId: project.versions[0]!.id,
  });
  project = projects.assignTask(owner, project.id, {
    requestId: 'claim-current-step',
    expectedRevision: project.revision,
    status: 'claimed',
    target: {
      runId: run.id,
      statementVersionId: project.versions[0]!.id,
      observationRef: { sequence: current.sequence, stateDigest: current.snapshot.stateDigest },
      taskRef: { id: task.id, version: task.version },
    },
  });
  const feedback = projects.submitFeedback(owner, project.id, {
    requestId: 'discussion',
    kind: 'discussion',
    text: '留存已审阅的数学讨论',
    visibility: 'members',
  });
  project = projects.detail(owner, project.id);
  const issue = projects.createIssue(owner, project.id, {
    requestId: 'issue',
    expectedRevision: project.revision,
    title: '复核陈述范围',
    text: '记录待补条件。',
  });
  const jobs = {
    list: (viewer: string) => (viewer === owner ? [run, alternate] : []),
    get: (viewer: string, id: string) => (viewer === owner ? [run, alternate].find(item => item.id === id) : undefined),
  } as WebJobs;
  const knowledge = new WebKnowledgeService(storage);
  const workspace = new WebResearchWorkspace(storage, jobs, projects, assets, knowledge);
  const problems = new WebResearchProblems(storage, jobs, projects, workspace);
  const stage = problems.saveStage(reader, run.id, project.id, {
    requestId: 'stage',
    evidenceDigest: problems.detail(reader, run.id, project.id).evidenceDigest,
    title: '阶段记录',
    conclusion: '暂时完成第一步',
    boundaries: '',
    unresolved: '复核第二步',
    next: '',
  });

  const expected = (viewer: string) =>
    researchHistoryRecords(viewer, {
      storage,
      projects,
      runs: [run, alternate].map(run =>
        viewer === owner ? { run, owned: true } : { run, owned: false, projectId: project.id },
      ),
      projectViews: [projects.detail(viewer, project.id)],
    });
  const ownerRecords = expected(owner);
  const readerRecords = expected(reader);
  assert(ownerRecords.some(row => row.task?.version === mathDigest('normalization') && row.source));
  assert(ownerRecords.some(row => row.task?.version === task.version && !row.source));
  assert(ownerRecords.some(row => row.title === 'Plan approval'));
  assert(ownerRecords.some(row => row.title === 'Plan edit'));
  assert(ownerRecords.some(row => row.title === old.guidance[0]!.text));
  assert(ownerRecords.some(row => row.title === feedback.text));
  assert(ownerRecords.some(row => row.title === issue.title));
  assert(readerRecords.some(row => row.title === stage.title && row.snapshot));
  assert(!ownerRecords.some(row => row.id === mathDigest(`stage:${stage.id}`)));

  const chatId = '12345678-1234-4234-8234-123456789abc';
  const longText = '数学'.repeat(50) + ' Emoji 🔢 Exact Search ' + '测试 '.repeat(175);
  storage.saveRecord(['owners', mathDigest(owner), 'conversations', `${chatId}.json`], {
    id: chatId,
    title: 'Private Workspace Chat',
    runId: run.id,
    messages: Array.from({ length: 45 }, (_, index) => ({
      id: `msg-${String(index).padStart(2, '0')}`,
      role: index % 2 === 0 ? 'user' : 'assistant',
      kind: 'text',
      text: longText,
      createdAt: run.createdAt,
      status: 'complete',
    })),
    createdAt: run.createdAt,
    updatedAt: run.updatedAt,
  });
  const draft = assets.create(owner, {
    requestId: 'searchable-skill',
    type: 'skill',
    name: 'Searchable Workspace Skill',
    description: 'Searchable release description',
    content: { instructions: 'Inspect the exact goal.' },
  });
  const publish = async (version: string, visibility: 'public' | 'private') => {
    const publication = await assets.publish(owner, draft.id, {
      requestId: `publish-${version}`,
      expectedRevision: assets.get(owner, draft.id).revision,
      version,
      releaseNotes: `Searchable release notes for ${version}`,
      license: 'MIT',
      visibility,
    });
    assert.equal((await assets.waitForPublication(owner, publication.id)).status, 'completed');
  };
  await publish('v1-public', 'public');
  await publish('v2-private', 'private');
  await publish('v3-withdrawn', 'public');
  assets.withdraw(owner, draft.id, {
    requestId: 'withdraw-v3',
    version: 'v3-withdrawn',
    expectedRevision: assets.get(owner, draft.id).revision,
  });
  const update = assets.update(owner, draft.id, {
    requestId: 'private-draft-revision',
    expectedRevision: assets.get(owner, draft.id).revision,
    description: 'Searchable unpublished workspace material',
  });
  assert(update.draft);
  const catalog = buildTheoremKnowledge([
    {
      name: 'Workspace.searchable',
      file: 'Saved.lean',
      type: 'True',
      typeKind: 'closed-task-type',
      kind: 'lemma',
      description: 'Searchable catalog has no readable origin',
      premises: [],
      files: { 'Saved.lean': 'namespace Workspace\nlemma searchable : True := by trivial\nend Workspace\n' },
      dependencies: { statement: [], proof: [], tasks: [], coverage: 'recorded' },
      provenance: {
        kind: 'solver-check',
        source: '/fixture/receipt',
        sourceDigest: 'a'.repeat(64),
        receiptIds: ['fixture'],
        environmentDigest: readingEnvironment,
        problemId: 'fixture',
      },
    },
  ]);
  knowledge.importCatalog(owner, catalog);
  const finding = 'Travel through the saved shared run.';
  const notes = 'Check the provenance link after revocation.';
  knowledge.importCatalog(
    reader,
    buildTheoremKnowledge([], undefined, [
      {
        evidence: 'recorded-advisory-not-replayed',
        acceptance: 'not-assessed',
        conclusion: 'inconclusive',
        summary: 'Searchable saved finding',
        finding,
        notes,
        scope: {
          problemId: 'fixture',
          problemReceiptDigest: 'b'.repeat(64),
          environmentDigest: readingEnvironment,
          source: { kind: 'research', statement: 'Check the route', statementKind: 'research-objective', premises: [] },
          dependencies: [],
        },
        evidenceRefs: [],
        obstructions: [],
        remainingObligations: [],
        reconsiderWhen: [],
        provenance: {
          source: '/fixture/receipt',
          sourceDigest: 'a'.repeat(64),
          runId: run.id,
          taskId: 'normalization',
          taskDigest: mathDigest('normalization'),
          groupId: 'fixture',
          deliveryId: 'fixture',
          sourceCommit: 'b'.repeat(40),
          findingDigest: mathDigest(finding),
          notesDigest: mathDigest(notes),
        },
      },
    ]),
  );

  const reservation = net.createServer().listen(0, '127.0.0.1');
  await once(reservation, 'listening');
  const { port } = reservation.address() as net.AddressInfo;
  await new Promise<void>(resolve => reservation.close(() => resolve()));
  const base = `http://127.0.0.1:${port}`;
  const env = {
    PATH: root,
    TMPDIR: root,
    THEOREMOS_WEB_DATA_ROOT: path.join(root, 'data'),
    THEOREMOS_WEB_PORT: String(port),
    THEOREMOS_WEB_PUBLIC_URL: base,
    THEOREMOS_WEB_AUTH: 'email',
    THEOREMOS_WEB_SMTP_URL: 'log:',
    THEOREMOS_WEB_ALLOWLIST: accounts.map(account => account.email).join(','),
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
    const deadline = Date.now() + 8000;
    while (!log.includes('web listening')) {
      assert(service.exitCode === null && Date.now() < deadline, log);
      await delay(25);
    }
    const json = async <T>(response: Response, status = 200): Promise<T> => {
      const body = await response.text();
      assert.equal(response.status, status, response.url + ': ' + body);
      return JSON.parse(body);
    };
    const login = async (email: string) => {
      const anonymous = await fetch(base + '/api/session');
      const cookie = anonymous.headers.getSetCookie()[0]!.split(';')[0]!;
      const { csrfToken } = await json<{ csrfToken: string }>(anonymous);
      const signed = await fetch(base + '/api/auth/password/login', {
        method: 'POST',
        headers: { cookie, 'x-csrf-token': csrfToken, 'content-type': 'application/json' },
        body: JSON.stringify({ email, password }),
      });
      await json(signed);
      return signed.headers
        .getSetCookie()
        .find(item => item.startsWith('theoremos_session='))!
        .split(';')[0]!;
    };
    const history = (id: string, cookie?: string) =>
      fetch(`${base}/api/research/workspace/history/${id}`, { headers: cookie ? { cookie } : undefined });
    assert.equal((await history(ownerRecords[0]!.id)).status, 401);
    const ownerCookie = await login(accounts[0]!.email);
    const readerCookie = await login(accounts[1]!.email);
    const readProblem = (kind: 'brief' | 'problem', actor?: string, projectId?: string, runId = run.id) =>
      fetch(`${base}/api/research/workspace/${kind}/${runId}${projectId ? `?project=${projectId}` : ''}`, {
        headers: actor ? { cookie: actor } : undefined,
      });
    const stable = (input: unknown) =>
      JSON.parse(JSON.stringify(input, (key, value) => (key === 'generatedAt' ? '<current timestamp>' : value)));
    assert.equal((await readProblem('brief')).status, 401);
    assert.equal((await readProblem('problem')).status, 401);
    assert.equal((await readProblem('brief', readerCookie)).status, 404);
    for (const [actor, cookie, projectId] of [
      [owner, ownerCookie, undefined],
      [owner, ownerCookie, project.id],
      [reader, readerCookie, project.id],
    ] as const) {
      assert.deepEqual(
        stable(await json(await readProblem('brief', cookie, projectId))),
        stable({ item: workspace.brief(actor, run.id, projectId) }),
      );
      assert.deepEqual(
        stable(await json(await readProblem('problem', cookie, projectId))),
        stable({ item: problems.detail(actor, run.id, projectId) }),
      );
    }
    assert.deepEqual(
      stable(await json(await readProblem('problem', readerCookie))),
      stable({ item: problems.detail(reader, run.id) }),
    );
    const historical = workspace.brief(reader, run.id, project.id).decisions.find(item => item.id === 'command-edit');
    assert.equal(historical?.before?.sequence, old.sequence);
    assert.equal(historical?.after?.tasks[0]?.objective, commandFrame.inspection.tasks[0]?.objective);
    const runPath = (projectId: string, runId = run.id) => `/api/research/theorems/${projectId}/runs/${runId}`;
    const readBoundRun = (route: string, actor?: string) =>
      fetch(base + route, { headers: actor ? { cookie: actor } : undefined });
    const legacyRunner = {
      run: () => {
        throw new Error('Unexpected model call in fixture');
      },
    } as unknown as WebRunner;
    const legacyJobs = new WebJobs(legacyRunner, { concurrency: 1, queueLimit: 1 }, { storage, knowledge });
    const legacyApi = new WebResearchApi(storage, legacyJobs, knowledge, legacyRunner);
    const bound = runPath(project.id);
    const impactPath = bound + '/work-impact';
    for (const [actor, cookie] of [
      [owner, ownerCookie],
      [reader, readerCookie],
    ] as const) {
      for (const planned of [[], ['normalization']]) {
        const expected = projects.workImpact(actor, project.id, run.id, planned);
        const actual = await json<typeof expected>(
          await readBoundRun(impactPath + '?taskIds=' + planned.join(','), cookie),
        );
        assert.deepEqual(actual, JSON.parse(JSON.stringify(expected)));
        assert.deepEqual(
          actual.items.map(item => item.reason),
          planned.length ? ['planned-change'] : [],
        );
        if (planned.length) {
          assert.equal(actual.items[0]!.canContinue, false);
          assert.equal(actual.items[0]!.canEnd, actor === owner);
        }
      }
    }
    try {
      for (const suffix of [
        '',
        '/observation',
        `/tasks/normalization/source?version=${old.sources[0]!.taskVersion}&commit=${old.sources[0]!.commit}`,
        '/checks/receipt-normalization',
        '/commands/command-edit',
        '/events?after=1',
        '/actions?after=1',
      ]) {
        const route = bound + suffix;
        const expected = await legacyApi.handle(
          new URL(base + route),
          'GET',
          reader,
          async () => undefined,
          () => {},
        );
        assert.deepEqual(
          await json(await readBoundRun(route, readerCookie), expected.status),
          JSON.parse(JSON.stringify(expected.body)),
          route,
        );
      }
    } finally {
      await legacyApi.close();
      await legacyJobs.close();
    }
    assert.equal((await readBoundRun(bound)).status, 404);
    assert.equal((await readBoundRun(bound + '/events?after=1.5', readerCookie)).status, 400);
    assert.equal(
      (await readBoundRun(bound + '/tasks/normalization/source?commit=unmatched', readerCookie)).status,
      404,
    );
    assert.equal((await readBoundRun(bound + '/checks/missing', readerCookie)).status, 404);
    const alternateExpected = problems.detail(owner, alternate.id);
    assert.equal(alternateExpected.brief.attempts.length, 2);
    assert.equal(alternateExpected.runState?.title, '已达到解题时间预算');
    assert.equal(alternateExpected.runState?.actions[0]?.id, 'task');
    assert.deepEqual(
      stable(await json(await readProblem('problem', ownerCookie, undefined, alternate.id))),
      stable({ item: alternateExpected }),
    );
    const search = (q: string, cookie?: string, kind?: string, offset?: string) =>
      fetch(
        `${base}/api/research/workspace/search?${new URLSearchParams({
          q,
          ...(kind === undefined ? {} : { kind }),
          ...(offset === undefined ? {} : { offset }),
        })}`,
        { headers: cookie ? { cookie } : undefined },
      );
    const parity = async (viewer: string, q: string, kind?: ResearchSearchKind, offset?: string) => {
      const expected = workspace.search(viewer, q.trim(), kind, Number(offset ?? 0));
      const actual = await json(await search(q, viewer === owner ? ownerCookie : readerCookie, kind, offset));
      assert.deepEqual(actual, JSON.parse(JSON.stringify(expected)), `${viewer} ${q} ${kind ?? ''} ${offset ?? ''}`);
      return expected;
    };
    assert.equal((await search('history')).status, 401);
    for (const invalid of [
      search('x'.repeat(129), ownerCookie),
      search('searchable', ownerCookie, 'incorrect-kind'),
      search('searchable', ownerCookie, 'lemma', '100001'),
      search('searchable', ownerCookie, 'lemma', '1.5'),
    ])
      assert.equal((await invalid).status, 400);
    await parity(owner, '  ');
    await parity(owner, ' SEARCHABLE  Workspace ');
    const pages = await parity(owner, ' EXAcT   SeArCh ', 'conversation');
    assert.equal(pages.total, 45);
    assert.equal(pages.nextOffset, 40);
    assert.equal((await parity(owner, ' EXAcT   SeArCh ', 'conversation', '0x28')).items.length, 5);
    const cases = [
      [owner, 'duplicate', 'problem'],
      [reader, 'duplicate', 'problem'],
      [owner, 'duplicate', 'lemma'],
      [reader, 'duplicate', 'route'],
      [owner, 'normalization', 'history'],
      [reader, '核对归一化', 'decision'],
      [reader, '复核第二步', 'stage'],
      [owner, 'SEARCHABLE', 'library'],
      [reader, 'SEARCHABLE', 'library'],
      [owner, 'Searchable catalog', 'lemma'],
    ] as const;
    for (const [viewer, q, kind] of cases) assert((await parity(viewer, q, kind)).total > 0);
    assert((await parity(reader, 'Searchable saved finding', 'route')).items[0]!.href.startsWith('theorems.html?'));
    assert.equal((await parity(reader, 'Exact Search', 'conversation')).total, 0);
    assert.equal((await parity(reader, 'v2-private', 'library')).total, 0);
    assert.equal((await parity(owner, 'v3-withdrawn', 'library')).total, 0);
    for (const [records, cookie] of [
      [ownerRecords, ownerCookie],
      [readerRecords, readerCookie],
    ] as const) {
      for (const record of records)
        assert.deepEqual(await json(await history(record.id, cookie)), JSON.parse(JSON.stringify({ item: record })));
    }
    assert.equal((await history(mathDigest(`stage:${stage.id}`), ownerCookie)).status, 404);
    const { csrfToken } = await json<{ csrfToken: string }>(
      await fetch(base + '/api/session', { headers: { cookie: readerCookie } }),
    );
    const stagePath = (runId: string) => `${base}/api/research/workspace/problem/${runId}/stages?project=${project.id}`;
    const saveStage = (data: unknown, runId = run.id, headers = { cookie: readerCookie, 'x-csrf-token': csrfToken }) =>
      fetch(stagePath(runId), {
        method: 'POST',
        headers: { ...headers, 'content-type': 'application/json' },
        body: JSON.stringify(data),
      });
    const oldInput = {
      requestId: stage.requestId,
      evidenceDigest: stage.evidenceDigest,
      title: stage.title,
      conclusion: stage.conclusion,
      boundaries: stage.boundaries,
      unresolved: stage.unresolved,
      next: stage.next,
    };
    assert.deepEqual(await json(await saveStage(oldInput), 201), JSON.parse(JSON.stringify({ item: stage })));
    const input = { ...oldInput, requestId: 'native-stage', title: '  Rust stage  ', conclusion: '  已完成整理  ' };
    assert.equal((await saveStage({ ...input, evidenceDigest: 'f'.repeat(64) })).status, 409);
    assert.equal((await saveStage({ ...input, title: '  ' })).status, 400);
    assert.equal((await saveStage(input, run.id, { cookie: readerCookie, 'x-csrf-token': 'invalid' })).status, 403);
    const results = await Promise.all([saveStage(input), saveStage(input)]);
    const native = (await json<{ item: ResearchStageConclusion }>(results[0]!, 201)).item;
    assert.equal(native.title, 'Rust stage');
    assert.equal(native.conclusion, '已完成整理');
    assert.equal(native.projectId, project.id);
    assert.equal(native.author?.id, projects.identity(reader));
    assert.deepEqual(await json(results[1]!, 201), { item: native });
    assert.deepEqual(problems.saveStage(reader, run.id, project.id, input), native);
    assert.equal(
      problems.detail(reader, run.id, project.id).stages.filter(item => item.requestId === input.requestId).length,
      1,
    );
    assert.equal((await saveStage({ ...input, conclusion: 'Changed' })).status, 409);
    assert.equal((await saveStage(input, alternate.id)).status, 409);
    const nativeHistory = mathDigest(`stage:${native.id}`);
    assert.deepEqual(await json(await history(nativeHistory, readerCookie)), {
      item: workspace.historyRecord(reader, nativeHistory),
    });
    assert.equal((await history(nativeHistory, ownerCookie)).status, 404);

    const personal = readingRun('eeeeeeee-1111-4111-8111-111111111111');
    personal.source = `\n${personal.source.trim()}\n\n`;
    storage.saveRun(owner, personal);
    const personalJobs = { get: (viewer: string, id: string) => storage.getRun(viewer, id) } as WebJobs;
    const before = storage.getRun(owner, personal.id);
    const { csrfToken: ownerCsrf } = await json<{ csrfToken: string }>(
      await fetch(base + '/api/session', { headers: { cookie: ownerCookie } }),
    );
    const ownerHeaders = { cookie: ownerCookie, 'x-csrf-token': ownerCsrf };
    const referenceStage = (stageId: string, input: unknown, runId = run.id, token = csrfToken) =>
      fetch(`${base}/api/research/workspace/problem/${runId}/stages/${stageId}/reference`, {
        method: 'POST',
        headers: { cookie: readerCookie, 'x-csrf-token': token, 'content-type': 'application/json' },
        body: JSON.stringify(input),
      });
    const referenceInput = { requestId: 'rust-stage-issue', projectId: project.id, text: '  Discuss evidence  ' };
    assert.equal((await referenceStage(native.id, referenceInput)).status, 403);
    project = projects.setMember(owner, project.id, projects.identity(reader), {
      requestId: 'grant-stage-editor',
      expectedRevision: projects.detail(owner, project.id).revision,
      role: 'collaborator',
    });
    assert.equal((await referenceStage(native.id, referenceInput, run.id, 'invalid')).status, 403);
    assert.equal((await referenceStage(native.id, { ...referenceInput, snapshot: { forged: true } })).status, 400);
    assert.equal((await referenceStage(native.id, referenceInput, alternate.id)).status, 404);
    const shared = await Promise.all([
      referenceStage(native.id, referenceInput),
      referenceStage(native.id, referenceInput),
    ]);
    const issue = (await json<{ item: ResearchIssue }>(shared[0]!, 201)).item;
    assert.deepEqual(await json(shared[1]!, 201), { item: issue });
    assert.equal(issue.title, native.title);
    assert.equal(issue.text, 'Discuss evidence');
    assert.equal(issue.statementVersionId, project.versions[0]!.id);
    assert.equal(issue.stageReference?.evidenceDigest, native.evidenceDigest);
    const snapshot = issue.stageReference!.snapshot;
    assert(native.snapshot.attempts.length > 0);
    assert.deepEqual(snapshot.attempts, []);
    assert.deepEqual(snapshot.outcomes, []);
    assert.deepEqual(snapshot.usage, { knownTokens: 0, missingEntries: 0, entries: [] });
    assert(snapshot.tasks.length > 0);
    for (const task of snapshot.tasks) {
      const href = new URL(task.href, base);
      assert.equal(href.searchParams.get('project'), project.id);
      assert.equal(href.searchParams.get('run'), run.id);
      assert.equal(href.searchParams.get('taskVersion'), task.version);
    }
    assert.deepEqual(
      JSON.parse(JSON.stringify(problems.referenceStage(reader, run.id, native.id, referenceInput))),
      issue,
    );
    assert.equal((await referenceStage(native.id, { ...referenceInput, title: 'A different issue' })).status, 409);

    const legacyReference = { ...referenceInput, requestId: 'legacy-stage-issue', title: 'Legacy stage' };
    const legacyIssue = problems.referenceStage(reader, run.id, stage.id, legacyReference);
    assert.deepEqual(
      await json(await referenceStage(stage.id, legacyReference), 201),
      JSON.parse(JSON.stringify({ item: legacyIssue })),
    );
    const start = (data: unknown, runId = personal.id, headers = ownerHeaders) =>
      fetch(`${base}/api/research/workspace/problem/${runId}/project`, {
        method: 'POST',
        headers: { ...headers, 'content-type': 'application/json' },
        body: JSON.stringify(data),
      });
    const startInput = { requestId: 'start-native', title: '  共同研究  ', confirmed: true };
    assert.equal((await start({ ...startInput, confirmed: false })).status, 400);
    assert.equal((await start(startInput, personal.id, { ...ownerHeaders, 'x-csrf-token': 'invalid' })).status, 403);
    assert.equal((await start(startInput, run.id, { cookie: readerCookie, 'x-csrf-token': csrfToken })).status, 404);
    const started = await Promise.all([start(startInput), start(startInput)]);
    const created = (await json<{ item: ResearchProjectDetail }>(started[0]!, 201)).item;
    assert.deepEqual(await json(started[1]!, 201), { item: created });
    assert.equal(created.title, startInput.title.trim());
    assert.equal(created.visibility, 'private');
    assert.equal(created.revision, 3);
    assert.equal(created.versions.length, 1);
    assert.equal(created.versions[0]!.source, personal.source);
    assert.equal(created.versions[0]!.sourceDigest, mathDigest(personal.source));
    assert.equal(created.versions[0]!.statement, personal.task);
    assert.equal(created.runs.length, 1);
    assert.equal(created.runs[0]!.runId, personal.id);
    assert.equal(created.runs[0]!.statementVersionId, created.versions[0]!.id);
    assert.equal(created.runs[0]!.exposure, 'members');
    assert.deepEqual(created.runs[0]!.grants, { guidance: false, edit: false, approve: false, proof: false });
    assert.deepEqual(storage.getRun(owner, personal.id), before);
    assert.deepEqual(
      JSON.parse(JSON.stringify(startResearchProject(personalJobs, projects, owner, personal.id, startInput))),
      created,
    );
    assert.equal((await start({ ...startInput, title: 'Different title' })).status, 409);
    const formalized = {
      ...personal,
      id: 'ffffffff-1111-4111-8111-111111111111',
      formalizationId: 'formalization-fixture',
      formalization: { id: 'formalization-fixture', original: 'Original natural language statement' },
    };
    storage.saveRun(owner, formalized);
    const partialInput = { ...startInput, requestId: 'start-partial', title: 'Resume a partial conversion' };
    const request = (step: string) =>
      `from-run-${mathDigest(`${formalized.id}:${partialInput.requestId}:${step}`).slice(0, 48)}`;
    const partial = projects.create(owner, {
      requestId: request('project'),
      title: partialInput.title,
      description: formalized.task,
      visibility: 'private',
    });
    const statement = projects.addVersion(
      owner,
      partial.id,
      {
        requestId: request('statement'),
        expectedRevision: 1,
        statement: formalized.formalization.original,
        source: formalized.source,
        environment: formalized.environment,
        assumptions: [],
        confirmation: { confirmed: true },
        formalizationId: formalized.formalizationId,
      },
      { preserveSource: true },
    );
    const resumed = (await json<{ item: ResearchProjectDetail }>(await start(partialInput, formalized.id), 201)).item;
    assert.equal(resumed.id, partial.id);
    assert.deepEqual(resumed.versions, statement.versions);
    assert.equal(resumed.revision, 3);
    assert.equal(resumed.runs[0]!.runId, formalized.id);

    project = projects.detail(owner, project.id);
    projects.setMember(owner, project.id, projects.identity(reader), {
      requestId: 'revoke',
      expectedRevision: project.revision,
      role: null,
    });
    for (const record of readerRecords) assert.equal((await history(record.id, readerCookie)).status, 404);
    assert.equal((await readProblem('brief', readerCookie, project.id)).status, 404);
    assert.equal((await readProblem('problem', readerCookie, project.id)).status, 404);
    assert.equal((await readProblem('problem', readerCookie)).status, 404);
    assert.equal((await readBoundRun(bound + '/observation', readerCookie)).status, 404);
    assert.equal((await saveStage(input)).status, 404);
    assert.equal((await referenceStage(native.id, referenceInput)).status, 404);
    assert.equal((await history(nativeHistory, readerCookie)).status, 404);
    for (const [q, kind] of [
      ['duplicate', 'problem'],
      ['normalization', 'history'],
      ['复核第二步', 'stage'],
    ] as const)
      assert.equal((await parity(reader, q, kind)).total, 0);
    await json(await history(ownerRecords[0]!.id, ownerCookie));
    assert((await parity(reader, 'Searchable saved finding', 'route')).items[0]!.href.startsWith('workspace.html?'));

    const projectFile = ['research', 'projects', project.id + '.json'];
    const stored = storage.getRecord<{ project: ResearchProjectDetail; feedback: ResearchFeedback[] }>(projectFile)!;
    const historicalGuidance = old.guidance[0]!;
    const recoveredFeedback: ResearchFeedback = {
      ...feedback,
      id: historicalGuidance.id,
      requestId: 'local-feedback-receipt',
      kind: 'guidance',
      delivery: { status: 'queued' },
      target: {
        runId: run.id,
        statementVersionId: project.versions[0]!.id,
        observationRef: historicalGuidance.observationRef!,
      },
    };
    storage.saveRecord(projectFile, { ...stored, feedback: [...stored.feedback, recoveredFeedback] });
    storage.saveRecord(recordPath, { ...current, guidance: [historicalGuidance] });
    storage.saveCommand(owner, run.id, historicalGuidance.id, {
      id: historicalGuidance.id,
      status: 'delivered',
      guidance: historicalGuidance,
    });
    const receiptPath = bound + '/commands/' + recoveredFeedback.requestId;
    const observed = await Promise.all([
      readBoundRun(receiptPath, ownerCookie),
      readBoundRun(receiptPath, ownerCookie),
    ]);
    for (const response of observed) {
      const { receipt } = await json<{ receipt: { id: string; guidance: { id: string } } }>(response);
      assert.equal(receipt.id, recoveredFeedback.requestId);
      assert.equal(receipt.guidance.id, recoveredFeedback.requestId);
    }
    const refreshed = projects.detail(owner, project.id);
    assert.equal(refreshed.revision, stored.project.revision + 1);
    assert.equal(refreshed.feedback.find(item => item.id === historicalGuidance.id)?.delivery.status, 'delivered');
    const { guidance } = await json<{ guidance: { id: string } }>(
      await readBoundRun(bound + '/guidance/' + recoveredFeedback.requestId, ownerCookie),
    );
    assert.equal(guidance.id, recoveredFeedback.requestId);
    assert.equal(projects.detail(owner, project.id).revision, refreshed.revision);

    const feedbackListUrl = `${base}/api/research/theorems/${project.id}/feedback`;
    const feedbackUrl = `${feedbackListUrl}/${recoveredFeedback.id}`;
    assert.deepEqual(await json(await fetch(feedbackListUrl, { headers: ownerHeaders })), {
      items: refreshed.feedback,
    });
    const discuss = (input: unknown, headers?: Record<string, string>) =>
      fetch(feedbackListUrl, {
        method: 'POST',
        headers: { ...headers, 'content-type': 'application/json' },
        body: JSON.stringify(input),
      });
    const legacyDiscussion = {
      requestId: feedback.requestId,
      kind: 'discussion',
      text: feedback.text,
      visibility: 'members',
    };
    assert.deepEqual(await json(await discuss(legacyDiscussion, ownerHeaders), 201), {
      item: projects.feedback(owner, project.id, feedback.id),
    });
    const readerHeaders = { cookie: readerCookie, 'x-csrf-token': csrfToken };
    const task = old.inspection.tasks[0]!;
    const discussion = {
      requestId: 'native-discussion-on-frozen-task',
      kind: 'discussion',
      text: 'Record a question about the archived normalization step.',
      sourceFeedbackId: feedback.id,
      context: {
        runId: run.id,
        statementVersionId: project.versions[0]!.id,
        observationRef: { sequence: old.sequence, stateDigest: old.snapshot.stateDigest },
        taskRef: { id: task.id, version: task.version },
        taskTitle: 'Client-provided text is not the archived title.',
      },
    };
    assert.equal((await discuss(discussion)).status, 401);
    assert.equal((await discuss(discussion, readerHeaders)).status, 404);
    assert.equal((await discuss({ ...discussion, visibility: 'public' }, ownerHeaders)).status, 403);
    assert.equal(
      (await discuss({ ...discussion, context: { ...discussion.context, commit: 'unknown' } }, ownerHeaders)).status,
      409,
    );
    const submitted = await Promise.all([discuss(discussion, ownerHeaders), discuss(discussion, ownerHeaders)]);
    const { item: savedDiscussion } = await json<{ item: ResearchFeedback }>(submitted[0]!, 201);
    assert.deepEqual(await json(submitted[1]!, 201), { item: savedDiscussion });
    assert.equal(savedDiscussion.visibility, 'members');
    assert.equal(savedDiscussion.discussionContext?.taskTitle, task.objective || task.theorem || task.id);
    assert.deepEqual(projects.submitFeedback(owner, project.id, discussion), savedDiscussion);
    assert.equal((await discuss({ ...discussion, text: 'changed request' }, ownerHeaders)).status, 409);
    assert.equal(
      projects.detail(owner, project.id).activity.filter(event => event.feedbackId === savedDiscussion.id).length,
      1,
    );
    const deciding = projects.feedback(owner, project.id, recoveredFeedback.id);
    assert.deepEqual(await json(await fetch(feedbackUrl, { headers: ownerHeaders })), { item: deciding });
    assert.equal((await fetch(feedbackUrl, { headers: { cookie: readerCookie } })).status, 404);
    const decide = (decision: unknown, headers = ownerHeaders) =>
      fetch(feedbackUrl + '/decision', {
        method: 'POST',
        headers: { ...headers, 'content-type': 'application/json' },
        body: JSON.stringify(decision),
      });
    const decision = {
      requestId: 'native-feedback-decision',
      expectedRevision: deciding.revision,
      status: 'accepted' as const,
      reason: 'Keep the historical evidence with the review.',
      evidenceRefs: ['edit:plan-edit', 'plan:approved-plan'],
      planVersion: 'approved-plan',
      taskRefs: [{ id: 'normalization', version: old.inspection.tasks[0]!.version }],
    };
    assert.equal((await decide({ ...decision, planVersion: 'unrecorded' })).status, 409);
    assert.equal(
      (await decide({ ...decision, taskRefs: [{ id: 'normalization', version: 'unrecorded' }] })).status,
      409,
    );
    assert.equal((await decide(decision, { ...ownerHeaders, 'x-csrf-token': 'invalid' })).status, 403);
    const decisions = await Promise.all([decide(decision), decide(decision)]);
    const decided = (await json<{ item: ResearchFeedback }>(decisions[0]!)).item;
    assert.deepEqual(await json(decisions[1]!), { item: decided });
    assert.deepEqual(decided.decision.evidenceRefs, [
      'edit:plan-edit',
      'plan:approved-plan',
      `task:normalization@${old.inspection.tasks[0]!.version}`,
    ]);
    assert.equal(decided.decision.sourcePlanVersion, 'approved-plan');
    assert.equal(decided.decision.actor?.kind, 'human');
    assert.deepEqual(
      JSON.parse(JSON.stringify(projects.decideFeedback(owner, project.id, deciding.id, decision))),
      decided,
    );
    assert.equal((await decide({ ...decision, reason: 'Different content for the same receipt.' })).status, 409);
    const legacyDecision = {
      ...decision,
      requestId: 'legacy-feedback-decision',
      expectedRevision: decided.revision,
      status: 'needs-info' as const,
    };
    const legacyDecided = projects.decideFeedback(owner, project.id, deciding.id, legacyDecision);
    assert.deepEqual(await json(await decide(legacyDecision)), JSON.parse(JSON.stringify({ item: legacyDecided })));
    assert.equal(legacyDecided.decisionHistory?.[0]?.status, 'accepted');

    project = projects.update(owner, project.id, {
      requestId: 'publish-project-fixture',
      expectedRevision: projects.detail(owner, project.id).revision,
      visibility: 'public',
    });
    project = projects.bindRun(owner, project.id, {
      requestId: 'publish-bound-run-fixture',
      expectedRevision: project.revision,
      runId: run.id,
      statementVersionId: project.versions[0]!.id,
      exposure: 'public',
    });
    const publicRun = await json<{ summary: { id: string }; observation: null; share: { sharedAt: string } }>(
      await readBoundRun(bound + '/observation'),
    );
    assert.equal(publicRun.summary.id, run.id);
    assert.equal(publicRun.observation, null);
    assert.deepEqual(
      publicRun.share,
      JSON.parse(JSON.stringify(shareSnapshot(storage.getRun(owner, run.id)!, publicRun.share.sharedAt))),
    );
    assert(!JSON.stringify(publicRun).includes('PRIVATE-CHECK-LOG'));
    assert(!JSON.stringify(publicRun).includes('PRIVATE-DIAGNOSTIC'));
    assert.equal((await readBoundRun(bound + '/checks/receipt-normalization')).status, 403);
    assert.equal((await readBoundRun(impactPath, readerCookie)).status, 403);
    assert.equal((await readBoundRun(runPath(project.id, alternate.id))).status, 404);
    const publicDiscussion = {
      ...discussion,
      requestId: 'public-discussion-on-frozen-task',
      sourceFeedbackId: undefined,
    };
    const { item: publishedDiscussion } = await json<{ item: ResearchFeedback }>(
      await discuss(publicDiscussion, readerHeaders),
      201,
    );
    assert.equal(publishedDiscussion.visibility, 'public');
    assert.equal(publishedDiscussion.authorReadable, true);
    assert.deepEqual(await json(await fetch(feedbackListUrl + '/' + publishedDiscussion.id)), {
      item: publishedDiscussion,
    });
    assert.equal((await fetch(feedbackListUrl + '/' + savedDiscussion.id)).status, 404);

    const collaborate = projects.setMember(owner, project.id, projects.identity(reader), {
      requestId: 'restore-handoff-recipient',
      expectedRevision: projects.detail(owner, project.id).revision,
      role: 'collaborator',
    });
    const handoff = projects.createHandoff(owner, project.id, {
      requestId: 'old-handoff',
      expectedRevision: collaborate.revision,
      recipientId: projects.identity(reader),
      target: collaborate.assignments.find(item => item.status === 'claimed')!.target,
      note: 'Review the saved normalization step.',
    });
    const changed = structuredClone(current);
    changed.sequence = 4;
    changed.snapshot.stateDigest = mathDigest('fixture task changed after the claim');
    changed.inspection.tasks[0]!.version = 'new-claim-version';
    const active = {
      ...storage.getRun(owner, run.id)!,
      status: 'running' as const,
      observation: changed,
    };
    storage.saveRun(owner, active);
    const beforeContinuation = projects.workImpact(owner, project.id, run.id);
    assert.deepEqual(await json(await readBoundRun(impactPath, ownerCookie)), beforeContinuation);
    const claim = beforeContinuation.items.find(item => item.kind === 'claim')!;
    assert.equal(claim.reason, 'task-changed');
    assert.equal(claim.canContinue, true);
    const continuation = {
      requestId: 'rust-continue-claim',
      expectedRevision: claim.revision,
      kind: 'claim',
      recordId: claim.recordId,
      action: 'continue',
      target: claim.currentTarget,
      text: 'Carry the saved responsibility to the current task.',
    };
    const continueWork = (input: unknown, headers = ownerHeaders) =>
      fetch(`${base}/api/research/theorems/${project.id}/work-continuations`, {
        method: 'POST',
        headers: { ...headers, 'content-type': 'application/json' },
        body: JSON.stringify(input),
      });
    assert.equal((await continueWork(continuation, readerHeaders)).status, 403);
    assert.equal((await continueWork({ ...continuation, expectedRevision: claim.revision - 1 })).status, 409);
    assert.equal((await continueWork({ ...continuation, target: claim.target })).status, 409);
    const responses = await Promise.all([continueWork(continuation), continueWork(continuation)]);
    const result = await json<{ impact: typeof beforeContinuation }>(responses[0]!);
    assert.deepEqual(await json(responses[1]!), result);
    assert.deepEqual(projects.continueWork(owner, project.id, continuation), result);
    const { assignments } = projects.detail(owner, project.id);
    assert.equal(assignments.filter(item => item.status === 'claimed').length, 1);
    const original = assignments.find(item => item.id === claim.recordId)!;
    assert.equal(original.status, 'released');
    const next = assignments.find(item => item.id === original.continuation?.recordId)!;
    assert.deepEqual(next.target, claim.currentTarget);
    assert.equal((await continueWork({ ...continuation, text: 'A conflicting retry' })).status, 409);
    const pendingHandoff = result.impact.items.find(item => item.recordId === handoff.id)!;
    const transfer = {
      ...continuation,
      requestId: 'rust-continue-handoff',
      expectedRevision: pendingHandoff.revision,
      kind: 'handoff',
      recordId: handoff.id,
      text: 'Use the current task version for the handoff.',
    };
    const moved = await json<{ impact: typeof beforeContinuation }>(await continueWork(transfer));
    assert.deepEqual(projects.continueWork(owner, project.id, transfer), moved);
    const { handoffs } = projects.collaboration(owner, project.id);
    const cancelled = handoffs.find(item => item.id === handoff.id)!;
    const replacement = handoffs.find(item => item.id === cancelled.continuation?.recordId)!;
    assert.equal(cancelled.status, 'cancelled');
    assert.equal(replacement.status, 'pending');
    assert.equal(replacement.recipient.id, handoff.recipient.id);
    assert.deepEqual(replacement.target, claim.currentTarget);
    console.log(
      'Rust workspace reads, stage writes, project creation, discussion and work continuation match TypeScript and permissions',
    );
  } finally {
    service.kill('SIGTERM');
    await closed;
  }
} finally {
  await assets.close();
  fs.rmSync(root, { recursive: true, force: true });
}
