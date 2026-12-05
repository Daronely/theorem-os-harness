import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { createHash, scryptSync } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { chromium } from 'playwright';
import { getWebEnvironments, webDefaults, webLimits, webTemplates } from '../apps/web/config';
import { WebJobs } from '../apps/web/jobs';
import { WebResearchApi } from '../apps/web/researchApi';
import type {
  ResearchAsset,
  ResearchAssetPreview,
  ResearchAssetRelease,
  ResearchLibraryUse,
  ResearchMathExample,
  ResearchPublication,
} from '../apps/web/researchAssetTypes';
import { WebResearchAssets } from '../apps/web/researchAssets';
import { WebResearchCollections } from '../apps/web/researchCollections';
import type { ResearchCollection } from '../apps/web/researchCollectionTypes';
import type {
  ResearchChangeRecordLink,
  ResearchJourney,
  ResearchJourneyEvolution,
  ResearchJourneyRecord,
  ResearchReadReceipt,
  ResearchUnreadChanges,
} from '../apps/web/researchJourneyTypes';
import type { ResearchAccountDraftResult } from '../apps/web/researchPersonalTypes';
import type {
  ResearchLibraryTrial,
  ResearchLibraryTrialHistory,
  ResearchLibraryTrialTarget,
} from '../apps/web/researchLibraryTrialTypes';
import { researchMathExampleSource } from '../apps/web/researchMathExamples';
import { researchOverview } from '../apps/web/researchOverview';
import type {
  ResearchActivity,
  ResearchAnnotationPage,
  ResearchContribution,
  ResearchPage,
  ResearcherProfile,
} from '../apps/web/researchProjectTypes';
import { WebResearchProjects } from '../apps/web/researchProjects';
import type { ResearchUsageLedger } from '../apps/web/researchWorkspaceTypes';
import type {
  ResearchHandoff,
  ResearchInvitation,
  ResearchInvitationLink,
  ResearchIssue,
} from '../apps/web/researchCollaborationTypes';
import { compareResearchReleases } from '../apps/web/researchReleaseComparison';
import { WebStorage } from '../apps/web/storage';
import { getLeanTaskEnvironment } from '../src/math/leanTaskEnvironment';
import { LIBRARY_PACK_SCHEMA, libraryPackDigest, type LibraryPack } from '../src/math/libraryPacks';
import { canonicalMathJson } from '../src/math/mathRuntimeIo';
import { writeLibraryCatalog } from '../src/solver/libraryCatalog';
import { buildTheoremKnowledge } from '../src/solver/theoremKnowledge';
import { readingRun } from '../tests/helpers/shareReadingFixture';

const temp = process.env.TMPDIR || '/data/lzh/default-storage/tmp';
const root = fs.mkdtempSync(path.join(fs.existsSync(temp) ? temp : os.tmpdir(), 'theoremos-workbench-'));
const tools = path.join(root, 'tools');
const data = path.join(root, 'data');
const dispatched = path.join(root, 'dispatched');
const checked = path.join(root, 'checked');
const binary = path.resolve('target/release/theoremos-web');
const realLean = process.argv.includes('--lean-publication');
const browserMode = process.argv.includes('--browser');
const checker = path.resolve('target/release/theoremos-web-check');
const leanPath = path.join(
  process.env.ELAN_HOME ?? path.join(os.homedir(), '.elan'),
  'toolchains/leanprover--lean4---v4.36.0/bin',
);
const email = 'workbench@example.org';
const password = 'local-fixture-password';
const account = { id: 'workbench-fixture', email, createdAt: new Date().toISOString() };
const colleague = { ...account, id: 'workbench-colleague', email: 'colleague@example.org' };
const salt = 'a'.repeat(32);
const digest = (text: string) => createHash('sha256').update(text).digest('hex');

async function until(check: () => boolean | Promise<boolean>) {
  const deadline = Date.now() + 8000;
  while (!(await check())) {
    assert(Date.now() < deadline, 'Workbench fixture did not reach the expected state');
    await delay(25);
  }
}

async function assetJson<T>(response: Response, status = 200): Promise<T> {
  const body = await response.text();
  assert.equal(response.status, status, response.url + ': ' + body);
  return JSON.parse(body);
}

async function workbench(
  exercise: (base: string, socketDir: string) => Promise<void>,
  settings: Record<string, string> = {},
  mode: 'native' | 'compatibility' = 'native',
) {
  const reservation = net.createServer().listen(0, '127.0.0.1');
  await once(reservation, 'listening');
  const port = (reservation.address() as net.AddressInfo).port;
  await new Promise<void>(resolve => reservation.close(() => resolve()));
  const base = `http://127.0.0.1:${port}`;
  const env = {
    PATH: mode === 'native' ? tools : [tools, path.join(root, 'compat-tools')].join(path.delimiter),
    TMPDIR: root,
    THEOREMOS_WEB_DATA_ROOT: data,
    THEOREMOS_WEB_PORT: String(port),
    THEOREMOS_WEB_PUBLIC_URL: base,
    THEOREMOS_WEB_AUTH: 'email',
    THEOREMOS_WEB_SMTP_URL: 'log:',
    THEOREMOS_WEB_ALLOWLIST: [email, colleague.email].join(','),
    ...(browserMode && { THEOREMOS_WEB_STATIC_ROOT: path.resolve('out/web') }),
    THEOREMOS_WEB_DOCKER_HOST: path.join(tools, 'supervisor'),
    THEOREMOS_TEST_DISPATCHED: dispatched,
    THEOREMOS_TEST_CHECKED: checked,
    ...(realLean && { THEOREMOS_TEST_PUBLICATION_CHECKER: checker, THEOREMOS_TEST_LEAN_PATH: leanPath }),
    ...settings,
  };
  if (mode === 'native') execFileSync('/bin/sh', ['-c', '! command -v bun && ! command -v node'], { env });
  const service = spawn(binary, mode === 'native' ? [] : ['--compatibility'], {
    env,
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  const closed = once(service, 'exit');
  let log = '';
  service.stderr.on('data', chunk => (log += chunk.toString()));
  try {
    await until(() => {
      assert.equal(service.exitCode, null, log);
      return log.includes('web listening');
    });
    const socketDir = fs.readdirSync(root).find(name => name.startsWith('theoremos-web-'));
    assert(socketDir);
    const sockets = path.join(root, socketDir);
    if (mode === 'native') {
      assert.deepEqual(fs.readdirSync(sockets), ['proof.sock']);
      const ready = await fetch(base + '/readyz');
      assert.equal(ready.status, 200, await ready.clone().text());
      assert.deepEqual(await ready.json(), { ready: true, maintenance: false, nativeTeam: true });
    } else assert(fs.existsSync(path.join(sockets, 'backend.sock')));
    await exercise(base, sockets);
  } finally {
    service.kill('SIGTERM');
    assert.deepEqual(await closed, [0, null], log);
  }
}

async function withoutBackend<T>(socketDir: string, exercise: () => Promise<T>): Promise<T> {
  const socket = path.join(socketDir, 'backend.sock');
  fs.renameSync(socket, socket + '.paused');
  try {
    return await exercise();
  } finally {
    fs.renameSync(socket + '.paused', socket);
  }
}

try {
  if (realLean) {
    fs.accessSync(checker, fs.constants.X_OK);
    fs.accessSync(path.join(leanPath, 'lean'), fs.constants.X_OK);
  }
  fs.mkdirSync(tools);
  fs.writeFileSync(
    path.join(tools, 'docker'),
    `#!/bin/sh
test "$1" = image && test "$2" = inspect || exit 1
printf '%s\n' 'v1|v1|v1|v1|v1|sha256:${'a'.repeat(64)}|v4'
`,
    { mode: 0o700 },
  );
  fs.writeFileSync(
    path.join(tools, 'supervisor'),
    `#!/usr/bin/python3
import json, os, subprocess, sys, tempfile
body = json.loads(sys.stdin.readline())
if sys.argv[1:] == ["precheck"]:
    assert body["withFiles"] is True
    with open(os.environ["THEOREMOS_TEST_CHECKED"], "w") as marker:
        marker.write(body["payload"])
    value = {"exitCode": 0, "output": "", "timedOut": False}
    checker = os.environ.get("THEOREMOS_TEST_PUBLICATION_CHECKER")
    if checker:
        with tempfile.TemporaryDirectory() as scratch:
            result = subprocess.run([checker, body["environment"], "files"], cwd=scratch,
                env={**os.environ, "PATH": os.environ["THEOREMOS_TEST_LEAN_PATH"]},
                input=body["payload"], text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=10)
            value = {"exitCode": result.returncode, "output": result.stdout, "timedOut": False}
    print(json.dumps({"kind": "value", "value": value}))
    sys.exit(0)
assert body["require_native"] is True
request = body["request"]
assert request["input"]["apiKey"] == "fixture-local-only"
with open(os.environ["THEOREMOS_TEST_DISPATCHED"], "w") as marker:
    json.dump({"id": request["id"], "configuration": request.get("researchConfiguration")}, marker)
assert sys.stdin.readline().strip() == "cancel"
`,
    { mode: 0o700 },
  );
  const storage = new WebStorage(data);
  const passwordRecord = {
    algorithm: 'scrypt',
    salt,
    digest: scryptSync(password, Buffer.from(salt, 'hex'), 64, { N: 32_768, maxmem: 64 * 1024 * 1024 }).toString('hex'),
  };
  for (const fixture of [account, colleague]) {
    const filename = `${digest(fixture.email)}.json`;
    storage.saveRecord(['accounts', filename], fixture);
    storage.saveRecord(['passwords', filename], passwordRecord);
  }
  let signed = '';
  let colleagueCookie = '';
  let runId = '';
  let projectId = '';
  let restoredPublication: ResearchPublication | undefined;
  const owner = `account:${account.id}`;
  const legacyProjects = new WebResearchProjects(storage);
  const colleagueOwner = `account:${colleague.id}`;
  const moduleFile = 'Submission/Library/WorkbenchFixture.lean';
  const moduleSource = 'theorem workbenchLibrary : True := by trivial\n';
  const originRunId = 'published-fixture';
  const originCommit = 'a'.repeat(40);
  const origin = { kind: 'run', runId: originRunId, proofDigest: digest(moduleSource) };
  const pack: LibraryPack = {
    schema: LIBRARY_PACK_SCHEMA,
    modules: [
      {
        file: moduleFile,
        source: moduleSource,
        origin: {
          kind: 'run',
          runId: originRunId,
          commit: originCommit,
          file: 'Submission.lean',
          receiptDigest: 'b'.repeat(64),
        },
      },
    ],
  };
  const receipt = {
    schema: 'theorem-os.research-library-check.v1',
    packDigest: libraryPackDigest(pack),
    environment: 'standard',
    environmentDigest: getLeanTaskEnvironment('standard').dependencyDigest,
    passed: true,
    exitCode: 0,
    timedOut: false,
    diagnostics: [],
    checkedAt: account.createdAt,
  };
  const receiptId = digest(canonicalMathJson(receipt));
  storage.saveRecord(['research', 'checks', receiptId + '.json'], receipt, true);
  const assets = new WebResearchAssets(storage, {
    identity: viewer => legacyProjects.identity(viewer),
    resolveMathematics: async () => ({
      environment: 'standard',
      environmentDigest: getLeanTaskEnvironment('standard').dependencyDigest,
      pack,
      declarations: [{ name: 'workbenchLibrary', file: moduleFile, type: 'True' }],
    }),
    validateMathematics: async () => ({ passed: true, receiptRefs: [receiptId] }),
  });
  const legacyCollections = new WebResearchCollections({ storage, projects: legacyProjects, assets });
  const publish = async (asset: ResearchAsset, visibility: 'private' | 'public' = 'private') => {
    const publication = await assets.publish(owner, asset.id, {
      requestId: 'publish-fixture',
      expectedRevision: asset.revision,
      version: 'v1',
      license: 'MIT',
      visibility,
    });
    const result = await assets.waitForPublication(owner, publication.id);
    assert.equal(result.status, 'completed', result.reason);
    return result.release!;
  };
  const library = await publish(
    assets.create(owner, {
      requestId: 'native-library',
      type: 'mathematics',
      name: 'Workbench theorem',
      content: { source: origin },
    }),
  );
  const skill = await publish(
    assets.create(owner, {
      requestId: 'native-expert',
      type: 'skill',
      name: 'Workbench expert',
      description: 'Check the theorem hypothesis.',
      content: { instructions: 'Inspect the exact goal.', inputs: ['Inspect the exact goal'] },
    }),
  );
  const shared = await publish(
    assets.create(owner, {
      requestId: 'public-library',
      type: 'mathematics',
      name: 'Published workbench theorem',
      area: 'Logic',
      content: { source: origin },
    }),
    'public',
  );
  const publicRelease = assets.release('public', shared.assetId, shared.version);
  const publicDraftEdit = {
    requestId: 'private-working-title',
    expectedRevision: assets.get(owner, shared.assetId).revision,
    name: 'Private draft title',
    description: 'Unpublished workbench notes',
  };
  const publicDraft = assets.update(owner, shared.assetId, publicDraftEdit);
  legacyProjects.recordAssetContribution(owner, {
    requestId: 'shared-release-contribution',
    assetId: shared.assetId,
    version: shared.version,
    digest: shared.digest,
    title: publicRelease.name,
    kind: 'mathematics',
    visibility: 'public',
  });
  const selection = { libraries: [library], skills: [skill] };
  const expectedConfiguration = assets.freezeNativeTeam(owner, selection, 'standard');
  await assets.close();
  const originRun = readingRun(originRunId);
  delete originRun.observation;
  originRun.status = 'completed';
  originRun.result = { status: 'evaluated_passed', proof: moduleSource, report: { solution_commit: originCommit } };
  storage.saveRun(owner, originRun);

  const consumer = readingRun('private-library-consumer');
  const ledgerRoute = '/api/research/workspace/usage';
  const knowledgeRoute = '/api/research/workspace/knowledge/';
  const ledgerOwner = ['owners', digest(colleagueOwner)];
  const ledgerFormalizationId = '11111111-1111-4111-8111-111111111111';
  const finding = 'Keep the dependency after a fresh check.';
  const notes = 'A saved observation from an isolated fixture.';
  const knowledge = buildTheoremKnowledge(
    [
      {
        name: 'Ledger.example',
        file: 'Saved.lean',
        type: 'True',
        typeKind: 'closed-task-type',
        kind: 'lemma',
        description: 'A saved theorem.',
        premises: [],
        files: { 'Saved.lean': 'namespace Ledger\nlemma example : True := by trivial\nend Ledger\n' },
        dependencies: { statement: [], proof: [], tasks: [], coverage: 'recorded' },
        provenance: {
          kind: 'solver-check',
          source: '/fixture/receipt',
          sourceDigest: 'a'.repeat(64),
          receiptIds: ['fixture'],
          environmentDigest: 'fixture',
          problemId: 'fixture',
        },
      },
    ],
    undefined,
    [
      {
        evidence: 'recorded-advisory-not-replayed',
        acceptance: 'not-assessed',
        conclusion: 'inconclusive',
        summary: 'A saved route',
        finding,
        notes,
        scope: {
          problemId: 'fixture',
          problemReceiptDigest: 'b'.repeat(64),
          environmentDigest: 'fixture',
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
          runId: 'fixture',
          taskId: 'fixture',
          taskDigest: 'a'.repeat(64),
          groupId: 'fixture',
          deliveryId: 'fixture',
          sourceCommit: 'b'.repeat(40),
          findingDigest: digest(finding),
          notesDigest: digest(notes),
        },
      },
    ],
  );
  const knowledgeIds = [knowledge.entries[0]!.id, knowledge.routeFindings![0]!.id];
  const observed = consumer.observation!;
  const consumerCommit = 'c'.repeat(40);
  const consumerProof =
    'import Submission.Library.WorkbenchFixture\n\ntheorem consumerGoal : True := workbenchLibrary\n';
  const consumerDigest = digest(consumerProof);
  const consumerTarget = {
    theoremName: 'consumerGoal',
    proofPath: 'Submission.lean',
    declarationHash: digest('consumer goal'),
  };
  const reference = { name: 'workbenchLibrary', file: moduleFile };
  observed.inspection.problem.targets = [consumerTarget];
  observed.inspection.tasks = [];
  observed.sources = [];
  observed.checks = [];
  consumer.status = 'completed';
  consumer.researchConfiguration = assets.freezeNativeTeam(colleagueOwner, { libraries: [shared] }, 'standard');
  consumer.result = {
    status: 'evaluated_passed',
    proof: consumerProof,
    report: {
      status: 'evaluated_passed',
      runId: observed.solverRunId,
      problemId: observed.inspection.problem.id,
      solution_commit: consumerCommit,
      usage: { inputTokens: 1600, outputTokens: 400 },
      evaluator: {
        status: 'passed',
        method: 'host-lean-kernel-all-targets',
        verification: {
          passed: true,
          commit: consumerCommit,
          sourceDigest: consumerDigest,
          verification: {
            schema: 'deepscientist.mathematics.verification-batch/v1',
            status: 'kernel_verified',
            targetCommit: consumerCommit,
            results: [
              {
                status: 'kernel_verified',
                targetCommit: consumerCommit,
                claim: 'statement',
                proofPath: consumerTarget.proofPath,
                theoremName: consumerTarget.theoremName,
                sourceDeclarationHash: consumerTarget.declarationHash,
                receiptId: 'private-consumer-receipt',
                declarationReferences: { statement: [], proof: [reference] },
              },
            ],
          },
        },
      },
    },
  };
  storage.saveRun(colleagueOwner, consumer);
  storage.saveRecord([...ledgerOwner, 'formalizations', ledgerFormalizationId, 'record.json'], {
    owner: colleagueOwner,
    formalization: {
      id: ledgerFormalizationId,
      runId: consumer.id,
      original: 'Saved formalization',
      environment: consumer.environment,
      model: consumer.model,
      providerId: consumer.providerId,
      status: 'cancelled',
      createdAt: consumer.createdAt,
      updatedAt: consumer.updatedAt,
      progress: { phase: 'finishing', tokens: 500 },
    },
  });
  storage.saveExplanation(colleagueOwner, 'e'.repeat(64), {
    id: 'saved-usage-explanation',
    runId: consumer.id,
    target: 'Fixture.辅助',
    language: 'zh',
    status: 'cancelled',
    createdAt: consumer.createdAt,
    updatedAt: consumer.updatedAt,
    model: consumer.model,
    effort: 'high',
    maxRunSeconds: 60,
    maxTotalTokens: 1000,
    progress: { phase: 'finishing', tokens: 40, updatedAt: consumer.updatedAt },
  });
  storage.saveRecord(
    [...ledgerOwner, 'usage-rates.json'],
    [{ providerId: consumer.providerId, model: consumer.model, currency: 'USD', perMillion: 2.5 }],
  );
  const colleagueId = legacyProjects.identity(colleagueOwner);
  legacyProjects.saveProfile(colleagueOwner, {
    requestId: 'colleague-profile',
    expectedRevision: 0,
    displayName: 'Colleague',
    visibility: 'public',
  });
  const legacyInput = { requestId: 'legacy-project', title: 'Already saved in the workbench' };
  const legacyProject = legacyProjects.create(owner, legacyInput);
  await workbench(async base => {
    const home = await fetch(base + '/', { redirect: 'manual' });
    assert.equal(home.status, 302);
    assert.equal(home.headers.get('location'), '/login.html');
    if (browserMode) {
      const browser = await chromium.launch();
      try {
        const page = await browser.newPage();
        const wasm = page.waitForResponse(response => response.url() === base + '/browser/workbench_bg.wasm');
        await page.goto(base + '/login.html?lang=en');
        assert.equal((await wasm).headers()['content-type'], 'application/wasm');
        await page.locator('#use-password').click();
        await page.locator('#password-submit:enabled').waitFor();
        await page.fill('#password-email', email);
        await page.fill('#login-password', password);
        await page.click('#password-submit');
        await page.waitForURL(url => url.pathname === '/');
        assert.equal((await (await page.request.get(base + '/api/session')).json()).account.email, email);
      } finally {
        await browser.close();
      }
    }
    const initial = await fetch(base + '/api/session');
    assert.equal(initial.status, 200);
    const bootstrap = initial.headers.getSetCookie()[0]!.split(';')[0]!;
    const context = await initial.json();
    assert.deepEqual(context.environments, getWebEnvironments());
    assert.deepEqual(context.templates, webTemplates);
    assert.deepEqual(context.defaults, webDefaults);
    assert.deepEqual(context.limits, webLimits);
    const login = await fetch(base + '/api/auth/password/login', {
      method: 'POST',
      headers: { cookie: bootstrap, 'x-csrf-token': context.csrfToken, 'content-type': 'application/json' },
      body: JSON.stringify({ email, password }),
    });
    assert.equal(login.status, 200, await login.clone().text());
    signed = login.headers
      .getSetCookie()
      .find(cookie => cookie.startsWith('theoremos_session='))!
      .split(';')[0]!;
    const session = await (await fetch(base + '/api/session', { headers: { cookie: signed } })).json();
    assert.equal(session.account.email, email);
    const headers = { cookie: signed, 'x-csrf-token': session.csrfToken, 'content-type': 'application/json' };
    const pending = await fetch(base + '/api/session');
    const colleagueLogin = await fetch(base + '/api/auth/password/login', {
      method: 'POST',
      headers: {
        cookie: pending.headers.getSetCookie()[0]!.split(';')[0]!,
        'x-csrf-token': (await pending.json()).csrfToken,
        'content-type': 'application/json',
      },
      body: JSON.stringify({ email: colleague.email, password }),
    });
    assert.equal(colleagueLogin.status, 200, await colleagueLogin.clone().text());
    colleagueCookie = colleagueLogin.headers
      .getSetCookie()
      .find(cookie => cookie.startsWith('theoremos_session='))!
      .split(';')[0]!;
    const colleagueSession = await (
      await fetch(base + '/api/session', { headers: { cookie: colleagueCookie } })
    ).json();
    const colleagueHeaders = {
      ...headers,
      cookie: colleagueCookie,
      'x-csrf-token': colleagueSession.csrfToken,
    };
    const profileInput = {
      requestId: 'native-profile-edit',
      expectedRevision: 1,
      displayName: 'Colleague',
      visibility: 'public',
      fields: ['Logic'],
      links: ['https://example.org/research'],
    };
    const saveProfile = (input: unknown) =>
      fetch(base + '/api/research/profile', {
        method: 'PUT',
        headers: colleagueHeaders,
        body: JSON.stringify(input),
      });
    assert.equal((await saveProfile({ ...profileInput, expectedRevision: 0 })).status, 409);
    assert.equal((await saveProfile({ ...profileInput, links: ['ftp://example.org/'] })).status, 400);
    const savedProfile = legacyProjects.saveProfile(colleagueOwner, {
      ...profileInput,
      requestId: 'compatible-profile-receipt',
    });
    assert.deepEqual(await assetJson(await saveProfile({ ...profileInput, requestId: 'compatible-profile-receipt' })), {
      item: savedProfile,
    });
    const newProfile = { ...profileInput, expectedRevision: savedProfile.revision, bio: 'Profile edited with Rust.' };
    const updatedProfile = await assetJson<{ item: ResearcherProfile }>(await saveProfile(newProfile));
    assert.equal(updatedProfile.item.revision, 3);
    assert.equal(updatedProfile.item.createdAt, savedProfile.createdAt);
    assert.deepEqual(legacyProjects.saveProfile(colleagueOwner, newProfile), updatedProfile.item);
    assert.equal((await saveProfile({ ...newProfile, bio: 'Conflicting retry' })).status, 409);
    const followUrl = base + '/api/research/follows/person/' + colleagueId;
    const follow = { requestId: 'native-follow-person', following: true };
    const changeFollow = (input: typeof follow, method = 'POST') =>
      fetch(followUrl, { method, headers, body: JSON.stringify(input) });
    assert.deepEqual(await assetJson(await changeFollow(follow)), {
      item: legacyProjects.follow(owner, 'person', colleagueId, follow),
    });
    assert.equal(legacyProjects.profile(owner, colleagueId).following, true);
    const unfollow = { requestId: 'native-unfollow-person', following: false };
    assert.deepEqual(await assetJson(await changeFollow(unfollow, 'DELETE')), { item: { following: false } });
    const notifications = base + '/api/research/notifications';
    assert.equal((await fetch(notifications)).status, 401);
    const mark = { requestId: 'native-notification-cutoff', through: new Date().toISOString() };
    assert.deepEqual(
      await assetJson(await fetch(notifications + '/read', { method: 'POST', headers, body: JSON.stringify(mark) })),
      { item: legacyProjects.readNotifications(owner, mark) },
    );
    const assetsUrl = base + '/api/research/library';
    const readAsset = (suffix: string, actor?: typeof headers) => fetch(assetsUrl + suffix, { headers: actor });
    const writeAsset = (suffix: string, method: string, input: unknown, actor = headers) =>
      fetch(assetsUrl + suffix, { method, headers: actor, body: JSON.stringify(input) });
    const previewAsset = async (route: string, actor = headers) =>
      (await assetJson<{ item: ResearchAssetPreview }>(await readAsset(route + '/preview', actor))).item;
    const startPublication = async (route: string, input: unknown, actor = headers) =>
      (await assetJson<{ item: ResearchPublication }>(await writeAsset(route + '/publish', 'POST', input, actor), 202))
        .item;
    const readPublication = (id: string, actor = headers) =>
      fetch(base + '/api/research/publications/' + id, { headers: actor });
    const finishPublication = async (publication: ResearchPublication, actor = headers) => {
      await until(async () => {
        publication = (await assetJson<{ item: ResearchPublication }>(await readPublication(publication.id, actor)))
          .item;
        return publication.status === 'completed' || publication.status === 'failed';
      });
      return publication;
    };
    const sharedRoute = '/' + shared.assetId;
    const sharedVersion = sharedRoute + '/releases/' + shared.version;
    assert.deepEqual(await assetJson(await writeAsset(sharedRoute, 'PATCH', publicDraftEdit)), { item: publicDraft });
    for (const asset of [library, skill]) {
      const detail = '/' + asset.assetId;
      assert.deepEqual(await assetJson(await readAsset(detail, headers)), { item: assets.get(owner, asset.assetId) });
      assert.equal((await readAsset(detail, colleagueHeaders)).status, 404);
      assert.equal((await readAsset(detail + '/releases/' + asset.version)).status, 404);
    }
    const ownerList = await assetJson<{ items: ResearchAsset[] }>(await readAsset('?mine=1', headers));
    assert.deepEqual(
      new Set(ownerList.items.map(item => item.id)),
      new Set([library.assetId, skill.assetId, shared.assetId]),
    );
    assert(ownerList.items.every(item => item.editable && item.draft));
    const filtered =
      '?type=mathematics&environment=standard&area=Logic&q=WORKBENCHLIBRARY&author=' + publicRelease.authorId;
    for (const actor of [undefined, colleagueHeaders]) {
      assert.deepEqual(await assetJson(await readAsset(sharedRoute, actor)), {
        item: assets.get('public', shared.assetId),
      });
      assert.deepEqual(await assetJson(await readAsset(filtered, actor)), {
        items: [assets.get('public', shared.assetId)],
      });
      assert.deepEqual(await assetJson(await readAsset('?mine=1', actor)), { items: [] });
    }
    assert.deepEqual(await assetJson(await readAsset('?type=mathematics&environment=mathlib')), { items: [] });
    assert.deepEqual(await assetJson(await readAsset(sharedVersion)), { item: publicRelease });
    assert.deepEqual(await assetJson(await readAsset(sharedVersion + '/checks/' + receiptId)), { item: receipt });
    assert.equal((await readAsset(sharedVersion + '/checks/' + 'f'.repeat(64))).status, 404);
    assert.equal(
      (await readAsset('/' + library.assetId + '/releases/' + library.version + '/checks/' + receiptId)).status,
      404,
    );
    const download = await readAsset(sharedVersion + '?download=1', colleagueHeaders);
    assert.equal(
      download.headers.get('content-disposition'),
      `attachment; filename="theoremos-${shared.assetId}-${shared.version}.json"`,
    );
    assert.deepEqual(await assetJson<ResearchAssetRelease>(download), publicRelease);
    const sourceRoute = sharedVersion + '/source';
    const useRoute = sharedVersion + '/uses';
    const unusedRunner = {
      readiness: async () => assert.fail('Reading library releases must not check workers'),
      run: async () => assert.fail('Reading library releases must not start a solver run'),
    };
    const legacyJobs = new WebJobs(unusedRunner, { concurrency: 1, queueLimit: 1 }, { storage });
    legacyJobs.knowledge.importCatalog(colleagueOwner, knowledge);
    const legacyReads = new WebResearchApi(storage, legacyJobs, legacyJobs.knowledge, unusedRunner);
    const legacyRead = async (suffix: string, viewer?: string) => {
      const result = await legacyReads.handle(
        new URL(assetsUrl + suffix),
        'GET',
        viewer,
        async () => assert.fail('Reading a library release has no request body'),
        () => assert.fail('Reading a library release must not request a write'),
      );
      assert.equal(result?.status, 200);
      return result.body;
    };
    try {
      assert.equal((await fetch(base + ledgerRoute)).status, 401);
      const ledger = await assetJson<ResearchUsageLedger>(
        await fetch(base + ledgerRoute, { headers: colleagueHeaders }),
      );
      assert.deepEqual(ledger, JSON.parse(JSON.stringify(legacyReads.workspace.ledger(colleagueOwner))));
      assert.equal(ledger.knownTokens, 2540);
      assert.equal(ledger.groups.length, 1);
      assert.deepEqual(
        ledger.groups[0]!.entries.map(entry => entry.stage),
        ['formalization', 'proof', 'explanation'],
      );
      assert.equal(ledger.estimates[0]!.entries, 3);
      const privateLedger = await assetJson<ResearchUsageLedger>(await fetch(base + ledgerRoute, { headers }));
      assert.equal(privateLedger.knownTokens, 0);
      assert.equal(privateLedger.missingEntries, 1);
      assert.equal(privateLedger.entryCount, 1);
      for (const id of knowledgeIds) {
        const url = base + knowledgeRoute + id;
        assert.equal((await fetch(url)).status, 401);
        assert.equal((await fetch(url, { headers })).status, 404);
        assert.deepEqual(await assetJson(await fetch(url, { headers: colleagueHeaders })), {
          item: legacyReads.workspace.knowledgeRecord(colleagueOwner, id),
        });
      }
      for (const search of [
        'limit=2&offset=1',
        'environment=standard',
        'area=Probability&limit=2',
        ...[
          'TheoremOS.BooleanCube.parseval',
          '有限和与差分',
          '尾概率 独立',
          '平方的平均值等于傅立叶系数平方和',
          'positive semidefinite matrix with trace 1',
          '相对熵等于联合权重相对于两个边际之积',
          'DefinitelyMissingModule',
        ].map(q => new URLSearchParams({ q }).toString()),
      ]) {
        const route = '/installed?' + search;
        assert.deepEqual(await assetJson(await readAsset(route)), await legacyRead(route), route);
      }
      const directory = (await legacyRead('/installed')) as { library: { catalogDigest: string } };
      const params = new URLSearchParams({
        file: 'Submission/Library/TheoremOS/Probability/Concentration.lean',
        catalogDigest: directory.library.catalogDigest,
      });
      const moduleRoute = '/installed/module?' + params;
      assert.deepEqual(await assetJson(await readAsset(moduleRoute, headers)), await legacyRead(moduleRoute, owner));
      assert.deepEqual(
        await assetJson(await readAsset(moduleRoute + '&view=source')),
        await legacyRead(moduleRoute + '&view=source'),
      );
      assert.equal((await readAsset('/installed?offset=-1')).status, 400);
      params.set('catalogDigest', 'a'.repeat(64));
      assert.equal((await readAsset('/installed/module?' + params)).status, 409);
      const ownerSource = await assetJson(await readAsset(sourceRoute, headers));
      assert.deepEqual(ownerSource, { item: { kind: 'owner', href: './?run=published-fixture&view=source' } });
      assert.deepEqual(ownerSource, await legacyRead(sourceRoute, owner));
      for (const [actor, viewer] of [
        [undefined, undefined],
        [colleagueHeaders, colleagueOwner],
      ] as const) {
        const source = await assetJson(await readAsset(sourceRoute, actor));
        assert.deepEqual(source, { item: { kind: 'published' } });
        assert.deepEqual(source, await legacyRead(sourceRoute, viewer));
        assert.equal(
          (await readAsset('/' + library.assetId + '/releases/' + library.version + '/source', actor)).status,
          404,
        );
      }
      const actualUses = await assetJson<{ items: ResearchLibraryUse[] }>(await readAsset(useRoute, colleagueHeaders));
      assert.deepEqual(actualUses, await legacyRead(useRoute, colleagueOwner));
      assert.deepEqual(actualUses.items, [
        {
          ...shared,
          runId: consumer.id,
          scope: 'original-proof',
          theorem: consumerTarget.theoremName,
          proofPath: consumerTarget.proofPath,
          commit: consumerCommit,
          sourceDigest: consumerDigest,
          status: 'checked-reference',
          evidence: 'recorded-not-replayed',
          proofStatus: 'checked',
          references: [reference],
          checkRefs: ['private-consumer-receipt'],
        },
      ]);
      for (const [actor, viewer] of [
        [undefined, undefined],
        [headers, owner],
      ] as const) {
        const uses = await assetJson(await readAsset(useRoute, actor));
        assert.deepEqual(uses, { items: [] });
        assert.deepEqual(uses, await legacyRead(useRoute, viewer));
      }
    } finally {
      await legacyReads.close();
    }

    const draftInput = {
      requestId: 'http-skill-draft',
      name: '  HTTP draft  ',
      type: 'skill',
      content: { instructions: 'Verify the context before using a source.' },
    };
    assert.equal((await writeAsset('', 'POST', draftInput, { ...headers, 'x-csrf-token': 'invalid' })).status, 403);
    const createdDraft = (await assetJson<{ item: ResearchAsset }>(await writeAsset('', 'POST', draftInput), 201)).item;
    assert.deepEqual(createdDraft, assets.create(owner, draftInput));
    assert.equal(createdDraft.name, 'HTTP draft');
    const draftRoute = '/' + createdDraft.id;
    const updateDraft = {
      requestId: 'http-skill-update',
      expectedRevision: createdDraft.revision,
      content: { instructions: 'Check the revised context.', roles: ['reviewer'], dependencies: [skill] },
    };
    assert.equal((await writeAsset(draftRoute, 'PATCH', updateDraft, colleagueHeaders)).status, 404);
    const updatedDraft = (await assetJson<{ item: ResearchAsset }>(await writeAsset(draftRoute, 'PATCH', updateDraft)))
      .item;
    assert.deepEqual(updatedDraft, assets.update(owner, createdDraft.id, updateDraft));
    assert.deepEqual(updatedDraft, assets.get(owner, createdDraft.id));
    assert.equal(
      (await writeAsset(draftRoute, 'PATCH', { ...updateDraft, requestId: 'http-stale-revision' })).status,
      409,
    );
    assert.equal((await writeAsset('', 'POST', { ...draftInput, name: 'Changed creation request' })).status, 409);
    assert.deepEqual(await assetJson(await writeAsset('', 'POST', draftInput), 201), { item: createdDraft });

    assert.equal((await readAsset(draftRoute + '/preview', colleagueHeaders)).status, 404);
    const skillPreview = await previewAsset(draftRoute);
    assert.deepEqual(skillPreview, await assets.preview(owner, createdDraft.id));
    const publishSkill = {
      requestId: 'http-skill-publish',
      expectedRevision: updatedDraft.revision,
      previewDigest: skillPreview.previewDigest,
      license: 'MIT',
      visibility: 'private',
    };
    assert.equal(
      (await writeAsset(draftRoute + '/publish', 'POST', { ...publishSkill, previewDigest: 'f'.repeat(64) })).status,
      409,
    );
    const publicSkill = await finishPublication(
      await startPublication(draftRoute, { ...publishSkill, requestId: 'http-public-skill', visibility: 'public' }),
    );
    assert.equal(publicSkill.status, 'failed');
    assert.equal(publicSkill.release, undefined);
    assert.equal((await readAsset(draftRoute + '/releases/' + publicSkill.version)).status, 404);

    const privatePreview = await previewAsset(draftRoute);
    const privateRequest = {
      ...publishSkill,
      previewDigest: privatePreview.previewDigest,
      expectedRevision: privatePreview.revision,
    };
    const pendingSkill = await startPublication(draftRoute, privateRequest);
    assert.equal((await readPublication(pendingSkill.id, colleagueHeaders)).status, 404);
    const publishedSkill = await finishPublication(pendingSkill);
    assert.equal(publishedSkill.status, 'completed', publishedSkill.reason);
    restoredPublication = publishedSkill;
    assert.deepEqual(await startPublication(draftRoute, privateRequest), publishedSkill);
    assert.deepEqual(await assets.publish(owner, createdDraft.id, privateRequest), publishedSkill);
    assert.equal(
      (await writeAsset(draftRoute + '/publish', 'POST', { ...privateRequest, license: 'Apache-2.0' })).status,
      409,
    );
    const skillReleaseRoute = draftRoute + '/releases/' + publishedSkill.version;
    const skillRelease = assets.release(owner, createdDraft.id, publishedSkill.version);
    assert.deepEqual(await assetJson(await readAsset(skillReleaseRoute, headers)), { item: skillRelease });
    assert.deepEqual(skillRelease.dependencies, [skill]);
    const { digest: skillDigest, ...unsignedSkill } = skillRelease;
    assert.equal(skillDigest, publishedSkill.release?.digest);
    assert.equal(digest(canonicalMathJson(unsignedSkill)), skillDigest);
    assert.equal((await readAsset(skillReleaseRoute, colleagueHeaders)).status, 404);

    const forkInput = { requestId: 'http-math-fork', version: shared.version, name: 'Derived workbench theorem' };
    const fork = (
      await assetJson<{ item: ResearchAsset }>(
        await writeAsset(sharedRoute + '/fork', 'POST', forkInput, colleagueHeaders),
        201,
      )
    ).item;
    assert.deepEqual(fork, assets.fork(colleagueOwner, shared.assetId, forkInput));
    assert.deepEqual(fork.derivedFrom, { assetId: shared.assetId, version: shared.version, digest: shared.digest });
    assert.equal((await readAsset('/' + fork.id, headers)).status, 404);
    const forkRoute = '/' + fork.id;
    const example: ResearchMathExample = {
      id: 'apply-workbench-library',
      title: 'Invoke the published theorem',
      declaration: 'workbenchLibrary',
      type: 'True',
      proof: 'by exact workbenchLibrary',
      argumentNotes: 'The theorem has no parameters.',
    };
    const updateUsage = async (requestId: string, authored: ResearchMathExample) => {
      const current = await previewAsset(forkRoute, colleagueHeaders);
      await assetJson(
        await writeAsset(
          forkRoute,
          'PATCH',
          {
            requestId,
            expectedRevision: current.revision,
            content: {
              ...fork.draft,
              usage: { conditions: 'No assumptions.', result: 'The stated goal follows.', examples: [authored] },
            },
          },
          colleagueHeaders,
        ),
      );
    };
    const publishFork = async (requestId: string) => {
      const preview = await previewAsset(forkRoute, colleagueHeaders);
      assert.deepEqual(preview, await assets.preview(colleagueOwner, fork.id));
      return finishPublication(
        await startPublication(
          forkRoute,
          {
            requestId,
            expectedRevision: preview.revision,
            previewDigest: preview.previewDigest,
            license: 'MIT',
            visibility: 'private',
          },
          colleagueHeaders,
        ),
        colleagueHeaders,
      );
    };
    if (realLean) {
      await updateUsage('invoke-invalid', { ...example, type: 'False' });
      const preview = await previewAsset(forkRoute, colleagueHeaders);
      assert.equal(preview.mathematicsUsage?.examples[0]?.type, 'False');
    }
    assert.equal(fs.existsSync(checked), false);
    if (realLean) {
      const rejected = await publishFork('reject-false-example');
      assert.equal(rejected.status, 'failed');
      assert.match(rejected.reason ?? '', /type mismatch/i);
      assert.equal((await readAsset(forkRoute + '/releases/' + rejected.version, colleagueHeaders)).status, 404);
      await updateUsage('invoke-corrected', example);
    }
    const publishedFork = await publishFork('http-math-publish');
    assert.equal(publishedFork.status, 'completed', publishedFork.reason);
    const forkVersion = forkRoute + '/releases/' + publishedFork.version;
    const forkRelease = assets.release(colleagueOwner, fork.id, publishedFork.version);
    assert.deepEqual(await assetJson(await readAsset(forkVersion, colleagueHeaders)), { item: forkRelease });
    assert.deepEqual(forkRelease.derivedFrom, fork.derivedFrom);
    assert.equal(forkRelease.mathematics?.packDigest, libraryPackDigest(pack));
    assert.deepEqual(forkRelease.mathematics?.source, publicRelease.mathematics?.source);
    assert.deepEqual(JSON.parse(fs.readFileSync(checked, 'utf8')).modules, [
      { file: moduleFile, source: moduleSource },
    ]);
    const newReceipt = forkRelease.mathematics?.receiptRefs[0];
    assert(newReceipt && newReceipt !== receiptId);
    const checkedFork = await assetJson<{ item: typeof receipt }>(
      await readAsset(forkVersion + '/checks/' + newReceipt, colleagueHeaders),
    );
    assert.equal(digest(canonicalMathJson(checkedFork.item)), newReceipt);
    assert.equal(checkedFork.item.passed, true);
    assert.equal(checkedFork.item.packDigest, libraryPackDigest(pack));
    if (realLean) {
      const checkedExample = forkRelease.mathematics?.usage?.examples[0];
      assert(checkedExample);
      const expected = researchMathExampleSource(forkRelease.mathematics!, example);
      assert.equal(checkedExample.source, expected.source);
      assert.equal(checkedExample.sourceDigest, digest(expected.source));
      assert.equal(checkedExample.check.receipt.checkedDeclaration, expected.name);
      assert.equal(checkedExample.check.receipt.passed, true);
      assert.equal(checkedExample.check.receipt.libraryPackDigest, libraryPackDigest(pack));
      assert.equal(digest(canonicalMathJson(checkedExample.check.receipt)), checkedExample.check.receiptId);
    }
    const publishedForkDetail = assets.get(colleagueOwner, fork.id);
    const withdrawInput = { requestId: 'http-withdraw-version', expectedRevision: publicDraft.revision };
    const withdrawRoute = sharedVersion + '/withdraw';
    assert.equal((await writeAsset(withdrawRoute, 'POST', withdrawInput, colleagueHeaders)).status, 404);
    const withdrawn = (await assetJson<{ item: ResearchAsset }>(await writeAsset(withdrawRoute, 'POST', withdrawInput)))
      .item;
    assert.deepEqual(withdrawn, assets.withdraw(owner, shared.assetId, { ...withdrawInput, version: shared.version }));
    assert.equal(withdrawn.releases[0]!.withdrawn, true);
    assert.equal(withdrawn.release, undefined);
    assert.equal((await readAsset(sharedRoute)).status, 404);
    assert.deepEqual(await assetJson(await readAsset(filtered)), { items: [] });
    assert.equal((await readAsset(sharedVersion + '?download=1', colleagueHeaders)).status, 404);
    assert.equal((await readAsset(sharedVersion + '/checks/' + receiptId)).status, 404);
    assert.deepEqual(await assetJson(await readAsset(sharedVersion, headers)), { item: publicRelease });
    assert.deepEqual(
      await assetJson(await writeAsset(sharedRoute + '/fork', 'POST', forkInput, colleagueHeaders), 201),
      { item: fork },
    );
    assert.equal(
      (await writeAsset(sharedRoute + '/fork', 'POST', { ...forkInput, requestId: 'after-withdraw' }, colleagueHeaders))
        .status,
      409,
    );
    assert.deepEqual(await assetJson(await readAsset(forkRoute, colleagueHeaders)), { item: publishedForkDetail });
    assert(
      !legacyProjects
        .profile(owner, legacyProjects.identity(owner))
        .contributions.some(item => item.assetId === shared.assetId),
    );
    const withdrawAll = { requestId: 'http-withdraw-asset', expectedRevision: withdrawn.revision };
    const removed = (
      await assetJson<{ item: ResearchAsset }>(await writeAsset(sharedRoute + '/withdraw', 'POST', withdrawAll))
    ).item;
    assert.deepEqual(removed, assets.withdraw(owner, shared.assetId, withdrawAll));
    assert.equal(removed.visibility, 'private');

    const configurationRequest = { selection, environment: 'standard', nativeTeam: true };
    const configure = (body: unknown, actor = headers) =>
      fetch(base + '/api/research/configuration', {
        method: 'POST',
        headers: actor,
        body: JSON.stringify(body),
      });
    const configuration = await configure(configurationRequest);
    assert.equal(configuration.status, 200, await configuration.clone().text());
    assert.deepEqual((await configuration.json()).item, expectedConfiguration);
    assert.equal((await configure(configurationRequest, colleagueHeaders)).status, 404);
    assert.equal(
      (
        await configure({
          ...configurationRequest,
          selection: { libraries: [{ ...library, digest: 'f'.repeat(64) }] },
        })
      ).status,
      409,
    );
    const projects = base + '/api/research/theorems';
    const change = (target: string, method: string, value: unknown, csrf = session.csrfToken) =>
      fetch(projects + target, {
        method,
        headers: { ...headers, 'x-csrf-token': csrf },
        body: JSON.stringify(value),
      });
    assert.deepEqual(await (await fetch(projects + '/' + legacyProject.id, { headers })).json(), {
      item: legacyProject,
    });
    const replay = await change('', 'POST', legacyInput);
    assert.equal(replay.status, 201, await replay.clone().text());
    assert.deepEqual((await replay.json()).item, legacyProject);

    const invitationProject = legacyProjects.create(owner, {
      requestId: 'invite-test-project',
      title: 'Invitation fixture',
    });
    const invitationRoute = '/' + invitationProject.id;
    const linkInput = {
      requestId: 'new-invitation-link',
      expectedRevision: invitationProject.revision,
      role: 'reader',
      confirmed: true,
    } as const;
    const { item: link } = await assetJson<{ item: ResearchInvitationLink }>(
      await change(invitationRoute + '/invitation-links', 'POST', linkInput),
      201,
    );
    assert.deepEqual(legacyProjects.createInvitationLink(owner, invitationProject.id, linkInput), link);
    const preview = base + '/api/research/invitation-links/' + link.token;
    assert.deepEqual(await assetJson(await fetch(preview)), {
      item: legacyProjects.invitationLinkPreview('public', link.token),
    });
    const joinVia = async (suffix: string, value: unknown) =>
      fetch(preview + suffix, { method: 'POST', headers: colleagueHeaders, body: JSON.stringify(value) });
    const confirmation = { requestId: 'accept-link', expectedRevision: link.revision, confirmed: true };
    const joined = await assetJson(await joinVia('/accept', confirmation));
    assert.deepEqual(joined, { item: legacyProjects.acceptInvitationLink(colleagueOwner, link.token, confirmation) });
    assert.deepEqual(await assetJson(await joinVia('/accept', confirmation)), joined);
    assert.deepEqual(await assetJson(await fetch(preview)), {
      item: { status: 'accepted', available: false, canAccept: false, member: false },
    });
    assert.equal((await fetch(projects + invitationRoute, { headers: colleagueHeaders })).status, 200);
    assert.equal((await fetch(projects + invitationRoute)).status, 404);
    const acceptedProject = legacyProjects.detail(owner, invitationProject.id);
    assert.equal(acceptedProject.members[0]?.role, 'reader');
    assert.deepEqual(acceptedProject.runs, []);
    const { item: revocableLink } = await assetJson<{ item: ResearchInvitationLink }>(
      await change(invitationRoute + '/invitation-links', 'POST', {
        ...linkInput,
        requestId: 'link-to-revoke',
        expectedRevision: acceptedProject.revision,
      }),
      201,
    );
    const revokeInput = { requestId: 'revoke-link', expectedRevision: revocableLink.revision };
    assert.deepEqual(
      await assetJson(
        await change(invitationRoute + '/invitation-links/' + revocableLink.id + '/revoke', 'POST', revokeInput),
      ),
      { item: legacyProjects.revokeInvitationLink(owner, invitationProject.id, revocableLink.id, revokeInput) },
    );
    assert.deepEqual(await assetJson(await fetch(base + '/api/research/invitation-links/' + revocableLink.token)), {
      item: { status: 'revoked', available: false, canAccept: false, member: false },
    });

    const publicProject = legacyProjects.create(owner, {
      requestId: 'join-test-project',
      title: 'Join fixture',
      visibility: 'public',
    });
    const applyInput = { requestId: 'apply-test', role: 'collaborator', note: 'Join the fixture.' } as const;
    const apply = () =>
      fetch(projects + '/' + publicProject.id + '/join-requests', {
        method: 'POST',
        headers: colleagueHeaders,
        body: JSON.stringify(applyInput),
      });
    const { item: application } = await assetJson<{ item: ResearchInvitation }>(await apply(), 201);
    assert.deepEqual(legacyProjects.requestJoin(colleagueOwner, publicProject.id, applyInput), application);
    const responseInput = { requestId: 'accept-application', expectedRevision: 0, action: 'accept' };
    const respond = '/' + publicProject.id + '/invitations/' + application.id + '/respond';
    const accepted = await assetJson(await change(respond, 'POST', responseInput));
    assert.deepEqual(accepted, {
      item: legacyProjects.respondInvitation(owner, publicProject.id, application.id, responseInput),
    });
    assert.equal(legacyProjects.detail(owner, publicProject.id).members[0]?.role, 'collaborator');

    const createInput = { requestId: 'native-project', title: 'Fixture study', fields: ['logic'] };
    assert.equal((await change('', 'POST', createInput, 'incorrect')).status, 403);
    const created = await change('', 'POST', createInput);
    assert.equal(created.status, 201, await created.clone().text());
    const project = (await created.json()).item;
    projectId = project.id;
    assert.deepEqual(legacyProjects.create(owner, createInput), project);
    const target = '/' + projectId;
    assert.equal((await fetch(projects + target)).status, 404);
    assert.equal((await change('', 'POST', { ...createInput, title: 'Changed request' })).status, 409);
    const source = 'theorem fixture : True := by trivial';
    const checkedSource = `import Submission.Library.WorkbenchFixture\n\n${source}`;
    const check = await fetch(base + '/api/precheck', {
      method: 'POST',
      headers,
      body: JSON.stringify({
        source: checkedSource,
        environment: 'standard',
        researchSelection: selection,
        nativeTeam: true,
      }),
    });
    assert.equal(check.status, 200, await check.clone().text());
    assert.equal((await check.json()).precheck.status, 'complete');
    assert.deepEqual(JSON.parse(fs.readFileSync(checked, 'utf8')), {
      source: checkedSource,
      sourceFile: 'Submission.lean',
      modules: [{ file: moduleFile, source: moduleSource }],
    });
    const versionResponse = await change(target + '/versions', 'POST', {
      requestId: 'version',
      expectedRevision: project.revision,
      statement: 'A true proposition',
      source: ' ' + source + '\n',
      environment: 'standard',
    });
    assert.equal(versionResponse.status, 201, await versionResponse.clone().text());
    const versioned = (await versionResponse.json()).item;
    const version = versioned.versions[0];
    assert.equal(version.source, source);
    assert.equal(version.sourceDigest, digest(source));
    assert.deepEqual(legacyProjects.detail(owner, projectId), versioned);
    const start = await fetch(base + '/api/runs', {
      method: 'POST',
      headers,
      body: JSON.stringify({
        task: 'Local fixture',
        source,
        environment: 'standard',
        providerId: 'sub2api',
        apiKey: 'fixture-local-only',
        model: 'deepseek-flash',
        effort: 'high',
        coordination: 'independent',
        workers: 1,
        researchMode: 'skill',
        nativeTeamCapacity: 2,
        researchSelection: selection,
      }),
    });
    assert.equal(start.status, 201, await start.clone().text());
    const admitted = (await start.json()).run;
    runId = admitted.id;
    assert.deepEqual(admitted.researchConfiguration, expectedConfiguration);
    await until(() => fs.existsSync(dispatched) && fs.statSync(dispatched).size > 0);
    assert.deepEqual(JSON.parse(fs.readFileSync(dispatched, 'utf8')), {
      id: runId,
      configuration: expectedConfiguration,
    });
    const cancel = await fetch(base + `/api/runs/${runId}/cancel`, { method: 'POST', headers });
    assert.equal(cancel.status, 200, await cancel.clone().text());
    assert.equal((await cancel.json()).run.status, 'cancelled');
    const bound = await change(target + '/runs', 'POST', {
      requestId: 'bind',
      expectedRevision: versioned.revision,
      statementVersionId: version.id,
      runId,
      grants: { approve: true },
    });
    assert.equal(bound.status, 201, await bound.clone().text());
    const binding = (await bound.json()).item;
    assert.equal(binding.runs[0].runId, runId);
    assert.equal(binding.runs[0].permissions.approve, true);
    assert(!('runOwner' in binding.runs[0]));
    assert.deepEqual(legacyProjects.detail(owner, projectId), binding);
    const inviteInput = {
      requestId: 'old-invitation',
      expectedRevision: binding.revision,
      recipientId: colleagueId,
      role: 'collaborator',
      note: 'Fixture invitation',
    };
    const { item: invite } = await assetJson<{ item: ResearchInvitation }>(
      await change(target + '/invitations', 'POST', inviteInput),
      201,
    );
    assert.deepEqual(legacyProjects.invite(owner, projectId, inviteInput), invite);
    const memberRoute = target + '/members/' + colleagueId;
    const memberInput = {
      requestId: 'add-member',
      expectedRevision: legacyProjects.detail(owner, projectId).revision,
      role: 'collaborator',
    };
    assert.equal((await fetch(projects + target, { headers: colleagueHeaders })).status, 404);
    assert.equal((await change(memberRoute, 'PUT', memberInput)).status, 409);
    const memberConfirmed = { ...memberInput, confirmMembersVisibility: true };
    const added = await change(memberRoute, 'PUT', memberConfirmed);
    assert.equal(added.status, 200, await added.clone().text());
    let collaboration = (await added.json()).item;
    assert.equal(collaboration.visibility, 'members');
    assert.deepEqual(legacyProjects.setMember(owner, projectId, colleagueId, memberConfirmed), collaboration);
    const invitations = legacyProjects.collaboration(owner, projectId).invitations;
    assert.equal(invitations.find(item => item.id === invite.id)?.status, 'joined');
    const sharedLedger = await assetJson<ResearchUsageLedger>(
      await fetch(base + ledgerRoute, { headers: colleagueHeaders }),
    );
    assert.equal(sharedLedger.groups.find(group => group.id === 'project:' + projectId)?.entries[0]?.shared, true);
    const collaborationRoute = projects + target + '/collaboration';
    assert.deepEqual(await (await fetch(collaborationRoute, { headers })).json(), {
      item: legacyProjects.collaboration(owner, projectId),
    });
    const peer = (await (await fetch(projects + target, { headers: colleagueHeaders })).json()).item;
    assert.equal(peer.permissions.edit, true);
    assert.equal(peer.runs[0].permissions.approve, true);

    const runRecord = ['owners', digest(owner), 'runs', runId];
    const environmentDigest = digest('standard fixture environment');
    const setFrame = (sequence: number, stateDigest: string, taskVersion: string, commit: string) => {
      storage.saveRecord([...runRecord, 'observations', sequence + '.json'], {
        webRunId: runId,
        sequence,
        snapshot: { stateDigest },
        inspection: {
          configuration: { environmentDigest },
          tasks: [
            {
              id: 'target',
              version: taskVersion,
              theorem: 'fixture',
              premises: [],
              proof: { commit, sourceDigest: digest(source), status: 'checked' },
            },
          ],
        },
        checks:
          sequence === 1
            ? []
            : [
                {
                  id: 'later-check',
                  taskId: 'target',
                  taskVersion,
                  commit,
                  sourceDigest: digest(source),
                  environmentDigest,
                  record: { passed: true },
                },
              ],
        sources: [
          {
            taskId: 'target',
            taskVersion,
            commit,
            source,
            environmentDigest,
            sourceDigest: digest(source),
            file: 'Submission.lean',
          },
        ],
      });
      storage.saveRecord([...runRecord, 'run.json'], {
        ...storage.getRecord<object>([...runRecord, 'run.json']),
        observationSequence: sequence,
      });
    };
    const firstCommit = '1'.repeat(40);
    const secondCommit = '2'.repeat(40);
    setFrame(1, 'a'.repeat(64), 'v1', firstCommit);
    const taskTarget = {
      runId,
      statementVersionId: version.id,
      observationRef: { sequence: 1, stateDigest: 'a'.repeat(64) },
      taskRef: { id: 'target', version: 'v1' },
    };
    const assign = (value: unknown) =>
      fetch(projects + target + '/assignments', {
        method: 'POST',
        headers: colleagueHeaders,
        body: JSON.stringify(value),
      });
    const claimInput = {
      requestId: 'claim',
      expectedRevision: collaboration.revision,
      status: 'claimed',
      target: taskTarget,
    };
    const claimed = await assign(claimInput);
    assert.equal(claimed.status, 200, await claimed.clone().text());
    collaboration = (await claimed.json()).item;
    const claim = collaboration.assignments[0];
    assert.equal(claim.author.id, colleagueId);
    assert.deepEqual(legacyProjects.assignTask(colleagueOwner, projectId, claimInput), collaboration);
    setFrame(2, 'b'.repeat(64), 'v2', secondCommit);
    const journeyRoute = base + '/api/research/workspace/problem/' + runId + '/journey';
    const evolution =
      journeyRoute +
      '/evolution?' +
      new URLSearchParams({
        project: projectId,
        at: '1',
        atState: taskTarget.observationRef.stateDigest,
      });
    const { item: timeline } = await assetJson<{ item: ResearchJourneyEvolution }>(
      await fetch(evolution, { headers: colleagueHeaders }),
    );
    assert.deepEqual(
      timeline.moments.map(({ changes }) => changes),
      [
        { added: 1, removed: 0, changed: 0, checks: 0, human: 0 },
        { added: 0, removed: 0, changed: 1, checks: 1, human: 0 },
      ],
    );
    assert.equal(timeline.selected?.attempt.tasks[0]?.source?.commit, firstCommit);
    assert.equal(timeline.selected?.brief.tasks[0]?.version, 'v1');
    assert.equal(timeline.selected?.brief.accepted, false);
    assert.deepEqual(timeline.selected?.attempt.checks, []);
    assert.equal(
      (await fetch(evolution.replace('a'.repeat(64), 'b'.repeat(64)), { headers: colleagueHeaders })).status,
      404,
    );
    const journeySource =
      base +
      '/api/research/workspace/problem/' +
      runId +
      '/journey/source?' +
      new URLSearchParams({
        project: projectId,
        task: 'target',
        taskVersion: 'v1',
        commit: firstCommit,
        sourceDigest: digest(source),
        environmentDigest,
        file: 'Submission.lean',
      });
    const historical = await assetJson<{
      item: { ref: { commit: string; observation: { sequence: number } }; source: { source: string } };
    }>(await fetch(journeySource, { headers: colleagueHeaders }));
    assert.equal(historical.item.ref.commit, firstCommit);
    assert.equal(historical.item.ref.observation.sequence, 1);
    assert.equal(historical.item.source.source, source);
    const beforeRelease = storage.getRecord([...runRecord, 'run.json']);
    const laterInput = { ...claimInput, expectedRevision: collaboration.revision };
    assert.equal((await assign({ ...laterInput, requestId: 'stale-task' })).status, 409);
    const released = await assign({ ...laterInput, requestId: 'release', status: 'released' });
    assert.equal(released.status, 200, await released.clone().text());
    collaboration = (await released.json()).item;
    assert.equal(collaboration.assignments[0].id, claim.id);
    assert.equal(collaboration.assignments[0].status, 'released');
    assert.deepEqual(storage.getRecord([...runRecord, 'run.json']), beforeRelease);

    const postAsColleague = (route: string, value: unknown) =>
      fetch(projects + target + route, {
        method: 'POST',
        headers: colleagueHeaders,
        body: JSON.stringify(value),
      });
    const handoffInput = {
      requestId: 'workbench-handoff',
      expectedRevision: collaboration.revision,
      recipientId: colleagueId,
      target: {
        ...taskTarget,
        observationRef: { sequence: 2, stateDigest: 'b'.repeat(64) },
        taskRef: { id: 'target', version: 'v2' },
      },
      note: 'Review the current version.',
    };
    const { item: handoff } = await assetJson<{ item: ResearchHandoff }>(
      await change(target + '/handoffs', 'POST', handoffInput),
      201,
    );
    assert.deepEqual(legacyProjects.createHandoff(owner, projectId, handoffInput), handoff);
    const response = { requestId: 'take-handoff', expectedRevision: 0, action: 'accept' };
    const handoffRoute = '/handoffs/' + handoff.id + '/respond';
    assert.equal((await change(target + handoffRoute, 'POST', response)).status, 403);
    const taken = await assetJson<{ item: ResearchHandoff }>(await postAsColleague(handoffRoute, response));
    assert.equal(taken.item.status, 'accepted');
    assert.deepEqual(legacyProjects.respondHandoff(colleagueOwner, projectId, handoff.id, response), taken.item);
    collaboration = legacyProjects.detail(owner, projectId);
    assert.equal(collaboration.assignments.find(item => item.target.taskRef?.version === 'v2')?.status, 'claimed');
    assert.deepEqual(storage.getRecord([...runRecord, 'run.json']), beforeRelease);

    const issueInput = {
      requestId: 'workbench-issue',
      expectedRevision: collaboration.revision,
      title: 'Review the first version',
      text: 'The issue stays bound to the first saved task.',
      target: taskTarget,
    };
    const { item: issue } = await assetJson<{ item: ResearchIssue }>(
      await change(target + '/issues', 'POST', issueInput),
      201,
    );
    assert.deepEqual(legacyProjects.createIssue(owner, projectId, issueInput), issue);
    const issueRoute = '/issues/' + issue.id;
    const replyInput = {
      requestId: 'workbench-proposal',
      expectedRevision: 0,
      kind: 'proposal',
      text: 'Review complete.',
    };
    const replied = await assetJson<{ item: ResearchIssue }>(
      await postAsColleague(issueRoute + '/replies', replyInput),
    );
    assert.deepEqual(legacyProjects.replyIssue(colleagueOwner, projectId, issue.id, replyInput), replied.item);
    const resolution = {
      requestId: 'workbench-resolution',
      expectedRevision: replied.item.revision,
      action: 'resolve',
      proposalId: replied.item.replies[0]?.id,
      text: 'Accepted for the original snapshot.',
    };
    const resolutionRoute = target + issueRoute + '/resolution';
    assert.equal((await change(resolutionRoute, 'POST', { ...resolution, expectedRevision: 0 })).status, 409);
    const resolvedIssue = await assetJson<{ item: ResearchIssue }>(await change(resolutionRoute, 'POST', resolution));
    assert.equal(resolvedIssue.item.status, 'resolved');
    assert.deepEqual(legacyProjects.resolveIssue(owner, projectId, issue.id, resolution), resolvedIssue.item);
    collaboration = legacyProjects.detail(owner, projectId);

    const annotations = base + '/api/research/runs/' + runId + '/annotations';
    const annotation = {
      requestId: 'private-source-note',
      text: 'A note on the saved first version.',
      target: { observationRef: taskTarget.observationRef, taskRef: taskTarget.taskRef },
      anchor: {
        kind: 'source',
        sourceDigest: digest(source),
        file: 'Submission.lean',
        startLine: 1,
        endLine: 1,
        quote: source,
      },
    };
    const writeNote = () => fetch(annotations, { method: 'POST', headers, body: JSON.stringify(annotation) });
    const note = await assetJson(await writeNote(), 201);
    assert.deepEqual(await assetJson(await writeNote(), 201), note);
    const annotationQuery = '?task=target&taskVersion=v1&commit=' + firstCommit;
    const notes = await assetJson<{ items: unknown[] }>(await fetch(annotations + annotationQuery, { headers }));
    assert.equal(notes.items.length, 1);
    assert.equal((await fetch(annotations + annotationQuery, { headers: colleagueHeaders })).status, 404);

    const sharedAnnotationUrl = target + '/runs/' + runId + '/annotations';
    const sharedNote = { ...annotation, requestId: 'project-source-note', text: 'A note shared with the project.' };
    const sharedCreated = await assetJson(await change(sharedAnnotationUrl, 'POST', sharedNote), 201);
    assert.deepEqual(sharedCreated, { item: legacyProjects.createAnnotation(owner, projectId, runId, sharedNote) });
    const sharedNotesUrl = projects + sharedAnnotationUrl + annotationQuery;
    const sharedNotes = await assetJson<ResearchAnnotationPage>(
      await fetch(sharedNotesUrl, { headers: colleagueHeaders }),
    );
    assert.deepEqual(
      sharedNotes,
      JSON.parse(
        JSON.stringify(
          legacyProjects.annotations(colleagueOwner, projectId, runId, {
            taskId: 'target',
            taskVersion: 'v1',
            commit: firstCommit,
          }),
        ),
      ),
    );
    assert.equal(sharedNotes.items[0]?.text, sharedNote.text);
    assert.equal((await fetch(sharedNotesUrl)).status, 401);
    collaboration = legacyProjects.detail(owner, projectId);

    const collections = base + '/api/research/collections';
    const bookmarkPost = (route: string, value: unknown) =>
      fetch(route, { method: 'POST', headers: colleagueHeaders, body: JSON.stringify(value) });
    const { item: folder } = await assetJson<{ item: ResearchCollection }>(
      await bookmarkPost(collections, { requestId: 'historical-folder', title: 'Historical task' }),
      201,
    );
    const folderUrl = collections + '/' + folder.id;
    const bookmark = {
      requestId: 'bookmark-historical-task',
      expectedRevision: folder.revision,
      target: { kind: 'task', runId, projectId, taskId: 'target', taskVersion: 'v1', commit: firstCommit },
      note: 'Keep this private note with the historical task.',
    };
    const mismatchedCommit = { ...bookmark, target: { ...bookmark.target, commit: secondCommit } };
    assert.equal((await bookmarkPost(folderUrl + '/items', mismatchedCommit)).status, 404);
    const { item: bookmarked } = await assetJson<{ item: ResearchCollection }>(
      await bookmarkPost(folderUrl + '/items', bookmark),
    );
    assert.equal(bookmarked.items[0]?.available, true);
    assert.equal(bookmarked.items[0]?.title, 'fixture');
    const href = bookmarked.items[0]?.href;
    assert(href);
    const bookmarkUrl = new URL(href, base);
    assert.equal(bookmarkUrl.searchParams.get('taskVersion'), 'v1');
    assert.equal(bookmarkUrl.searchParams.get('commit'), firstCommit);

    const remove = await change(memberRoute, 'PUT', {
      requestId: 'remove-member',
      expectedRevision: collaboration.revision,
      role: null,
    });
    assert.equal(remove.status, 200, await remove.clone().text());
    collaboration = (await remove.json()).item;
    assert.equal((await fetch(projects + target, { headers: colleagueHeaders })).status, 404);
    assert.equal((await fetch(sharedNotesUrl, { headers: colleagueHeaders })).status, 404);
    assert.equal((await fetch(journeySource, { headers: colleagueHeaders })).status, 404);
    assert.equal((await fetch(evolution, { headers: colleagueHeaders })).status, 404);
    const { item: inaccessible } = await assetJson<{ item: ResearchCollection }>(
      await fetch(folderUrl, { headers: colleagueHeaders }),
    );
    assert.equal(inaccessible.items[0]?.available, false);
    assert.equal(inaccessible.items[0]?.note, bookmark.note);
    assert.equal(inaccessible.items[0]?.title, undefined);
    assert.equal(inaccessible.items[0]?.href, undefined);
    assert.equal(
      legacyProjects.collaboration(owner, projectId).invitations.find(item => item.id === invite.id)?.status,
      'joined',
    );

    const updated = await change(target, 'PATCH', {
      requestId: 'publish',
      expectedRevision: collaboration.revision,
      visibility: 'public',
    });
    assert.equal(updated.status, 200, await updated.clone().text());
    assert.equal(
      (
        await change(target, 'PATCH', {
          requestId: 'stale',
          expectedRevision: collaboration.revision,
          title: 'An edit with a stale revision',
        })
      ).status,
      409,
    );
    const anonymous = (await (await fetch(projects + target)).json()).item;
    assert.deepEqual(anonymous, legacyProjects.detail('public', projectId));
    assert.equal(anonymous.permissions.manage, false);
    assert.deepEqual(anonymous.runs, []);
    assert.deepEqual(anonymous.assignments, []);
    assert.deepEqual(await (await fetch(collaborationRoute)).json(), {
      item: legacyProjects.collaboration('public', projectId),
    });
    const publicActivity = await (await fetch(projects + target + '/activity?after=1&limit=1')).json();
    assert.deepEqual(publicActivity, legacyProjects.activity('public', projectId, { after: 1, limit: 1 }));
    const page = await (await fetch(projects + '?field=logic&q=FIXTURE&limit=1')).json();
    assert.deepEqual(page, legacyProjects.list('public', { field: 'logic', q: 'FIXTURE', limit: 1 }));
  });
  // Reopen a publish interrupted after saving the immutable release but before indexing it.
  assert(restoredPublication?.release);
  const publicationFile = ['research', 'publications', restoredPublication.id + '.json'];
  const durablePublication = storage.getRecord<{ view: ResearchPublication }>(publicationFile)!;
  const { release: frozenRelease } = durablePublication.view;
  assert(frozenRelease);
  delete durablePublication.view.release;
  durablePublication.view.status = 'validating';
  storage.saveRecord(publicationFile, durablePublication);
  const assetFile = ['research', 'assets', frozenRelease.assetId, 'asset.json'];
  const unindexed = storage.getRecord<{ versions: string[]; revision: number }>(assetFile)!;
  unindexed.versions = unindexed.versions.filter(version => version !== frozenRelease.version);
  unindexed.revision--;
  storage.saveRecord(assetFile, unindexed);
  await workbench(async base => {
    const headers = { cookie: signed };
    const restored = await (await fetch(base + '/api/session', { headers })).json();
    assert.equal(restored.account.email, email);
    const run = await fetch(base + `/api/runs/${runId}`, { headers });
    assert.equal(run.status, 200);
    assert.equal((await run.json()).run.status, 'cancelled');
    const project = await fetch(base + '/api/research/theorems/' + projectId, { headers });
    assert.equal(project.status, 200);
    assert.deepEqual((await project.json()).item, legacyProjects.detail(owner, projectId));
    await until(() => storage.getRecord<{ view: ResearchPublication }>(publicationFile)?.view.status === 'completed');
    const publication = await fetch(base + '/api/research/publications/' + restoredPublication!.id, { headers });
    assert.equal(publication.status, 200);
    assert.deepEqual((await publication.json()).item.release, frozenRelease);
    assert.deepEqual(storage.getRecord<{ versions: string[] }>(assetFile)?.versions, [frozenRelease.version]);
  });
  const file = 'Submission/Library/Demo/Identity.lean';
  const source = 'namespace Demo\n/-- A local identity. -/\ndef identity (n : Nat) : Nat := n\nend Demo\n';
  const installed = writeLibraryCatalog(path.join(root, 'custom-library'), {
    id: 'fixture/custom',
    revision: 'v1',
    environment: 'mathlib',
    packs: [
      {
        schema: LIBRARY_PACK_SCHEMA,
        modules: [
          { file, source, origin: { kind: 'upstream', repository: 'offline-fixture', commit: 'a'.repeat(40), file } },
        ],
      },
    ],
  });
  await workbench(
    async base => {
      const route = base + '/api/research/library/installed';
      const directory = await (await fetch(route + '?q=Demo.identity')).json();
      assert.equal(directory.library.catalogDigest, installed.digest);
      assert.equal(directory.items[0]?.matchingInterfaces[0]?.name, 'Demo.identity');
      const detail = route + '/module?' + new URLSearchParams({ file, catalogDigest: installed.digest });
      assert.equal((await (await fetch(detail)).json()).item.definitions['Demo.identity'].body, 'n');
      const object = path.join(root, 'custom-library', 'objects', digest(source) + '.lean');
      fs.unlinkSync(object);
      assert.equal((await fetch(detail)).status, 503);
      assert.equal((await fetch(detail + '&view=source')).status, 503);
      assert.equal((await fetch(route)).status, 200);
    },
    { THEOREMOS_LIBRARY_CATALOG: installed.file, THEOREMOS_LIBRARY_CATALOG_SHA256: installed.digest },
  );
  const compatTools = path.join(root, 'compat-tools');
  fs.mkdirSync(compatTools);
  fs.symlinkSync(process.execPath, path.join(compatTools, 'bun'));
  await workbench(
    async (base, socketDir) => {
      const browser = { cookie: colleagueCookie };
      const { csrfToken } = await assetJson<{ csrfToken: string }>(
        await fetch(base + '/api/session', { headers: browser }),
      );
      const headers = { ...browser, 'x-csrf-token': csrfToken, 'content-type': 'application/json' };
      const libraryUrl = base + '/api/research/library';
      const projects = base + '/api/research/theorems';
      const write = (url: string, method: string, input: unknown) =>
        fetch(url, { headers, method, body: JSON.stringify(input) });
      const { items } = await assetJson<{ items: unknown[] }>(
        await fetch(base + '/api/research/library-trials', { headers: browser }),
      );
      assert(Array.isArray(items));
      const drafts = base + '/api/research/personal/drafts';
      const legacyDraftInput = {
        requestId: 'compatibility-account-draft',
        expectedRevision: 0,
        scope: { kind: 'problem', draftKey: 'compatibility-workbench' },
        value: {
          mode: 'natural',
          text: 'A personal draft from the compatibility writer.',
          settings: {
            providerId: 'sub2api',
            model: 'deepseek-flash',
            environment: 'standard',
            effort: 'high',
            participation: 'guided',
            maxRunSeconds: 0,
            maxTotalTokens: 0,
            research: { maxRunSeconds: 0, maxTotalTokens: 0, maxTurns: 0 },
          },
        },
        summary: 'Personal draft',
        deviceId: 'fixture-browser',
        deviceName: ' Fixture browser ',
        clientUpdatedAt: new Date().toISOString(),
      };
      const unusedRunner = {
        readiness: async () => assert.fail('Saving a personal draft must not check workers'),
        run: async () => assert.fail('Saving a personal draft must not start a solver run'),
      };
      const legacyJobs = new WebJobs(unusedRunner, { concurrency: 1, queueLimit: 1 }, { storage });
      const legacyDraftApi = new WebResearchApi(storage, legacyJobs, legacyJobs.knowledge, unusedRunner);
      const oldDraft = await (async () => {
        try {
          const response = await legacyDraftApi.handle(
            new URL(drafts),
            'POST',
            colleagueOwner,
            async () => legacyDraftInput,
            () => {},
          );
          assert.equal(response.status, 201);
          return (response.body as { item: ResearchAccountDraftResult }).item;
        } finally {
          await legacyDraftApi.close();
        }
      })();
      const publish = async (url: string, version: string, visibility: 'public' | 'private') => {
        const { item: preview } = await assetJson<{ item: ResearchAssetPreview }>(
          await fetch(url + '/preview', { headers: browser }),
        );
        const input = {
          requestId: 'default-publish-' + version,
          version,
          expectedRevision: preview.revision,
          previewDigest: preview.previewDigest,
          license: 'MIT',
          visibility,
        };
        const { item: pending } = await assetJson<{ item: ResearchPublication }>(
          await write(url + '/publish', 'POST', input),
          202,
        );
        const statusUrl = base + '/api/research/publications/' + pending.id;
        let settled = pending;
        await until(async () => {
          settled = (await assetJson<{ item: ResearchPublication }>(await fetch(statusUrl, { headers: browser }))).item;
          return settled.status === 'completed' || settled.status === 'failed';
        });
        assert.equal(settled.status, 'completed', settled.reason);
        assert.deepEqual(await assetJson(await write(url + '/publish', 'POST', input), 202), { item: settled });
        return settled;
      };
      let compatibilityProjectId = '';
      const { draft, published, privateRelease } = await withoutBackend(socketDir, async () => {
        const ownerBrowser = { cookie: signed };
        const ownerSession = await assetJson<{ csrfToken: string }>(
          await fetch(base + '/api/session', { headers: ownerBrowser }),
        );
        const ownerHeaders = {
          ...ownerBrowser,
          'content-type': 'application/json',
          'x-csrf-token': ownerSession.csrfToken,
        };
        const trialRun = readingRun(crypto.randomUUID());
        trialRun.status = 'completed';
        trialRun.source = 'theorem workbenchTrialGoal : True := by sorry\n';
        delete trialRun.result;
        const trialFrame = trialRun.observation!;
        const trialEnvironment = getLeanTaskEnvironment('standard').dependencyDigest;
        trialFrame.inspection.configuration.environmentDigest = trialEnvironment;
        trialFrame.inspection.tasks = [
          {
            ...trialFrame.inspection.tasks[0]!,
            id: 'trial-goal',
            version: 'fixture-v1',
            kind: 'goal',
            theorem: 'workbenchTrialGoal',
            objective: 'Use the frozen library',
            type: 'True',
            premises: [],
            plannedDependencies: [],
          },
        ];
        trialFrame.sources = [
          {
            ...trialFrame.sources[0]!,
            taskId: 'trial-goal',
            taskVersion: 'fixture-v1',
            source: trialRun.source,
            sourceDigest: digest(trialRun.source),
            environmentDigest: trialEnvironment,
          },
        ];
        trialFrame.checks = [];
        storage.saveRun(owner, trialRun);
        const releaseUrl = libraryUrl + '/' + library.assetId + '/releases/' + library.version;
        const { items: trialTargets } = await assetJson<{ items: ResearchLibraryTrialTarget[] }>(
          await fetch(releaseUrl + '/trial-targets', { headers: ownerBrowser }),
        );
        const trialTarget = trialTargets.find(item => item.ref.runId === trialRun.id);
        assert(trialTarget);
        assert.equal(trialTarget.declaration, 'workbenchTrialGoal');
        const prepareTrial = {
          requestId: 'prepare-disposable-library-trial',
          releaseDigest: library.digest,
          target: trialTarget.ref,
          declaration: 'workbenchLibrary',
          proof: 'by exact workbenchLibrary',
        };
        const submitTrial = (url: string, input: unknown) =>
          fetch(url, { method: 'POST', headers: ownerHeaders, body: JSON.stringify(input) });
        const { item: trial } = await assetJson<{ item: ResearchLibraryTrial }>(
          await submitTrial(releaseUrl + '/trials', prepareTrial),
          201,
        );
        assert.equal(trial.status, 'prepared');
        assert(trial.source.includes('import Submission.Library.WorkbenchFixture'));
        assert.equal(trial.libraryPackDigest, libraryPackDigest(pack));
        assert.deepEqual(await assetJson(await submitTrial(releaseUrl + '/trials', prepareTrial), 201), {
          item: trial,
        });
        assert.equal((await submitTrial(releaseUrl + '/trials', { ...prepareTrial, proof: 'by trivial' })).status, 409);
        const trialUrl = base + '/api/research/library-trials/' + trial.id;
        assert.equal((await fetch(trialUrl, { headers: browser })).status, 404);
        const confirmation = {
          requestId: 'check-disposable-library-trial',
          expectedDigest: trial.digest,
          confirmed: true,
        };
        const { item: checkedTrial } = await assetJson<{ item: ResearchLibraryTrial }>(
          await submitTrial(trialUrl + '/check', confirmation),
        );
        assert.equal(checkedTrial.status, realLean ? 'passed' : 'failed', JSON.stringify(checkedTrial.check));
        assert.equal(checkedTrial.check?.receipt.acceptance, 'not-assessed');
        assert.equal(checkedTrial.check?.receipt.checkedDeclaration, trialTarget.declaration);
        assert.deepEqual(await assetJson(await submitTrial(trialUrl + '/check', confirmation)), { item: checkedTrial });
        if (realLean) {
          const result = await assetJson<{ item: { source: string; trialId: string } }>(
            await fetch(trialUrl + '/prepare-attempt?digest=' + trial.digest, { headers: ownerBrowser }),
          );
          assert.equal(result.item.trialId, trial.id);
          assert.equal(result.item.source, trial.source);
        }
        trialFrame.sequence++;
        trialFrame.snapshot.stateDigest = digest(trialRun.id + ':advanced');
        trialFrame.inspection.tasks[0]!.version = 'fixture-v2';
        storage.saveRun(owner, trialRun);
        assert.equal((await fetch(trialUrl, { headers: ownerBrowser })).status, 409);
        const savedTrial = await assetJson<{ item: ResearchLibraryTrialHistory }>(
          await fetch(trialUrl + '/history', { headers: ownerBrowser }),
        );
        assert.equal(savedTrial.item.current, false);
        assert.deepEqual(savedTrial.item.trial, checkedTrial);
        storage.deleteRun(owner, trialRun.id);
        assert.deepEqual(await assetJson(await fetch(drafts, { headers: browser })), {
          account: true,
          items: [oldDraft.draft],
        });
        const savedDraft = drafts + '/' + oldDraft.draft.id + '?version=' + oldDraft.version.id;
        const draftUrl = drafts + '/' + oldDraft.draft.id;
        assert.deepEqual(await assetJson(await fetch(savedDraft, { headers: browser })), { item: oldDraft });
        assert.equal((await fetch(savedDraft, { headers: { cookie: signed } })).status, 404);
        assert.deepEqual(await assetJson(await write(drafts, 'POST', legacyDraftInput), 201), { item: oldDraft });
        const branchInput = {
          ...legacyDraftInput,
          expectedRevision: 1,
          requestId: 'draft-from-second-tab',
          value: { ...legacyDraftInput.value, text: 'Version from the second tab.' },
        };
        const { item: second } = await assetJson<{ item: ResearchAccountDraftResult }>(
          await write(drafts, 'POST', branchInput),
          201,
        );
        const parallelInput = {
          ...branchInput,
          requestId: 'draft-from-third-tab',
          value: { ...legacyDraftInput.value, text: 'Version from the third tab.' },
        };
        const { item: parallel } = await assetJson<{ item: ResearchAccountDraftResult }>(
          await write(drafts, 'POST', parallelInput),
          201,
        );
        assert.equal(second.conflict, false);
        assert.equal(parallel.conflict, true);
        assert.equal((await write(drafts, 'POST', { ...parallelInput, summary: 'Changed retry' })).status, 409);

        const formalizationId = crypto.randomUUID();
        const formalizationPath = ['owners', digest(colleagueOwner), 'formalizations', formalizationId, 'record.json'];
        const { settings, text } = branchInput.value;
        const submission = {
          ...settings,
          id: formalizationId,
          workflow: 'solve',
          humanReview: true,
          original: text,
        };
        const archive = {
          requestId: 'archive-submitted-version',
          versionId: second.version.id,
          action: 'submitted',
          submission: { kind: 'formalization', id: formalizationId },
        };
        assert.equal((await write(draftUrl, 'PATCH', archive)).status, 404);
        storage.saveRecord(formalizationPath, {
          owner: colleagueOwner,
          formalization: { ...submission, original: 'Another problem' },
        });
        assert.equal((await write(draftUrl, 'PATCH', archive)).status, 409);
        storage.saveRecord(formalizationPath, { owner: colleagueOwner, formalization: submission });
        const { item: archived } = await assetJson<{ item: ResearchAccountDraftResult }>(
          await write(draftUrl, 'PATCH', archive),
        );
        assert.deepEqual(
          archived.draft.versions.map(({ id, status }) => [id, status ?? 'open']),
          [
            [parallel.version.id, 'open'],
            [second.version.id, 'submitted'],
            [oldDraft.version.id, 'submitted'],
          ],
        );
        assert.equal(archived.version.submission?.href, 'formalize.html?id=' + formalizationId);
        assert.deepEqual(await assetJson(await write(draftUrl, 'PATCH', archive)), { item: archived });
        const discard = { requestId: 'discard-parallel-version', versionId: parallel.version.id, action: 'discard' };
        const { item: discarded } = await assetJson<{ item: ResearchAccountDraftResult }>(
          await write(draftUrl, 'PATCH', discard),
        );
        assert.equal(discarded.version.status, 'discarded');
        const { item: restored } = await assetJson<{ item: ResearchAccountDraftResult }>(
          await write(draftUrl, 'PATCH', { ...discard, requestId: 'restore-parallel-version', action: 'restore' }),
        );
        assert.equal(restored.version.status, 'open');
        assert.equal(restored.version.completedAt, undefined);
        assert.equal((await write(draftUrl, 'PATCH', { ...discard, action: 'restore' })).status, 409);
        storage.deleteRecord(formalizationPath);
        const journeyUrl = base + '/api/research/workspace/problem/' + runId + '/journey?project=' + projectId;
        const parent = storage.getRun(owner, runId)!;
        const followUpId = crypto.randomUUID();
        storage.saveRun(owner, {
          ...parent,
          id: followUpId,
          title: 'Follow-up from the frozen first version',
          source: 'theorem followUp : True := by trivial',
          observation: undefined,
          continueFrom: {
            runId,
            taskId: 'target',
            taskVersion: 'v1',
            commit: '1'.repeat(40),
            label: 'Frozen first version',
          },
        });
        const { item: journey } = await assetJson<{ item: ResearchJourney }>(
          await fetch(journeyUrl, { headers: { cookie: signed } }),
        );
        assert.equal(journey.selectedRunId, runId);
        const selected = journey.attempts.find(item => item.id === runId);
        assert.equal(selected?.projectId, projectId);
        assert.equal(selected?.tasks[0]?.task.version, 'v2');
        assert.equal(selected?.tasks[0]?.sourceStatus, 'available');
        assert.equal(
          journey.attempts.some(item => item.id === followUpId),
          true,
        );
        const edge = journey.lineage.find(item => item.toRunId === followUpId);
        assert.equal(edge?.status, 'recorded');
        assert.equal(edge?.source?.taskVersion, 'v1');
        const ledger = await assetJson<ResearchUsageLedger>(await fetch(base + ledgerRoute, { headers: browser }));
        assert.equal(ledger.knownTokens, 2540);
        const changeRun = readingRun(crypto.randomUUID());
        changeRun.status = 'completed';
        storage.saveRun(colleagueOwner, changeRun);
        const changeProblem = base + '/api/research/workspace/problem/' + changeRun.id;
        const changesUrl = changeProblem + '/changes';
        const readChanges = async () =>
          (await assetJson<{ item: ResearchUnreadChanges }>(await fetch(changesUrl, { headers: browser }))).item;
        const readChangeRecord = async (link: ResearchChangeRecordLink) => {
          const query = new URLSearchParams({ snapshot: link.snapshotDigest, record: link.id });
          return (
            await assetJson<{ item: ResearchJourneyRecord }>(
              await fetch(changeProblem + '/journey/record?' + query, { headers: browser }),
            )
          ).item;
        };
        const baseline = await readChanges();
        assert.equal(baseline.baselineCreated, true);
        assert.equal(baseline.revision, 1);
        assert.deepEqual(baseline.changes, []);
        const saveFinding = (finding: string) => {
          const frame = changeRun.observation!;
          frame.sequence++;
          frame.snapshot.stateDigest = digest(changeRun.id + ':' + frame.sequence);
          frame.inspection.tasks[0]!.finding = finding;
          storage.saveRun(colleagueOwner, changeRun);
        };
        saveFinding('First recorded finding');
        const viewed = await readChanges();
        const taskChange = viewed.changes.find(change => change.kind === 'task' && change.change === 'updated');
        assert(taskChange?.before && taskChange.after);
        assert.equal((await readChangeRecord(taskChange.before)).task?.finding, undefined);
        assert.equal((await readChangeRecord(taskChange.after)).task?.finding, 'First recorded finding');
        const readRequest = {
          requestId: 'mark-viewed-finding',
          expectedRevision: viewed.revision,
          snapshotDigest: viewed.snapshotDigest,
        };
        saveFinding('Later recorded finding');
        // The old writer can mark a Rust snapshot and the Rust route can replay its persisted receipt.
        const oldReadJobs = new WebJobs(unusedRunner, { concurrency: 1, queueLimit: 1 }, { storage });
        const oldReadApi = new WebResearchApi(storage, oldReadJobs, oldReadJobs.knowledge, unusedRunner);
        let legacySnapshot: string;
        try {
          const source = changeRun.observation!.sources[0]!;
          const discovery = new URL(base + '/api/research/library-discovery');
          discovery.search = new URLSearchParams({
            run: changeRun.id,
            task: source.taskId,
            taskVersion: source.taskVersion,
            commit: source.commit,
          }).toString();
          const legacyDiscovery = await oldReadApi.handle(
            discovery,
            'GET',
            colleagueOwner,
            async () => ({}),
            () => {},
          );
          assert.equal(legacyDiscovery.status, 200);
          assert.deepEqual(await assetJson(await fetch(discovery, { headers: browser })), legacyDiscovery.body);
          assert.equal((await fetch(discovery, { headers: { cookie: signed } })).status, 404);
          discovery.searchParams.set('commit', '0'.repeat(40));
          assert.equal((await fetch(discovery, { headers: browser })).status, 409);
          const summary = await oldReadApi.handle(
            new URL(changesUrl),
            'GET',
            colleagueOwner,
            async () => ({}),
            () => {},
          );
          assert.equal(summary.status, 200);
          legacySnapshot = (summary.body as { item: ResearchUnreadChanges }).item.snapshotDigest;
          const legacy = await oldReadApi.handle(
            new URL(changesUrl + '/read'),
            'POST',
            colleagueOwner,
            async () => readRequest,
            () => {},
          );
          assert.equal(legacy.status, 200);
          assert.deepEqual(await assetJson(await write(changesUrl + '/read', 'POST', readRequest)), legacy.body);
        } finally {
          await oldReadApi.close();
        }
        const remaining = await readChanges();
        assert.equal(remaining.revision, 2);
        assert.equal(remaining.counts.task, 1);
        assert.equal(remaining.snapshotDigest, legacySnapshot);
        assert.equal((await readChangeRecord(taskChange.after)).task?.finding, 'First recorded finding');
        const nextReadRequest = {
          requestId: 'mark-later-finding',
          expectedRevision: remaining.revision,
          snapshotDigest: remaining.snapshotDigest,
        };
        const marked = await assetJson<{ item: ResearchReadReceipt }>(
          await write(changesUrl + '/read', 'POST', nextReadRequest),
        );
        assert.equal(marked.item.revision, 3);
        assert.equal(marked.item.snapshotDigest, remaining.snapshotDigest);
        assert.deepEqual(await assetJson(await write(changesUrl + '/read', 'POST', nextReadRequest)), marked);
        assert.deepEqual((await readChanges()).changes, []);
        assert.equal(
          (await write(changesUrl + '/read', 'POST', { ...readRequest, requestId: 'stale-tab' })).status,
          409,
        );
        storage.deleteRun(colleagueOwner, changeRun.id);
        assert.equal(
          (
            await fetch(
              changeProblem +
                '/journey/record?' +
                new URLSearchParams({
                  snapshot: taskChange.after.snapshotDigest,
                  record: taskChange.after.id,
                }),
              { headers: browser },
            )
          ).status,
          404,
        );
        const saved = await assetJson<{ item: { name: string } }>(
          await fetch(base + knowledgeRoute + knowledgeIds[0], { headers: browser }),
        );
        assert.equal(saved.item.name, 'Ledger.example');
        const inboxProject = legacyProjects.create(owner, {
          requestId: 'inbox-fixture',
          title: 'Private inbox fixture',
        });
        const invitation = legacyProjects.invite(owner, inboxProject.id, {
          requestId: 'inbox-fixture-invite',
          expectedRevision: inboxProject.revision,
          recipientId: colleagueId,
          role: 'reader',
          note: 'A private invitation.',
        });
        const inbox = base + '/api/research/collaboration/inbox';
        const itemId = 'invitation:' + invitation.id;
        const inboxBefore = await assetJson<{ items: { id: string; read: boolean }[] }>(
          await fetch(inbox, { headers: browser }),
        );
        assert.equal(inboxBefore.items.find(item => item.id === itemId)?.read, false);
        const markInvitation = { requestId: 'default-mark-invitation', action: 'read' };
        await assetJson(await write(inbox + '/' + encodeURIComponent(itemId), 'POST', markInvitation));
        assert.equal(
          legacyProjects.collaborationInbox(colleagueOwner).items.find(item => item.id === itemId)?.read,
          true,
        );
        const follow = { requestId: 'default-follow-project', following: true };
        const followUrl = base + '/api/research/follows/theorem/' + projectId;
        assert.deepEqual(await assetJson(await write(followUrl, 'POST', follow)), {
          item: legacyProjects.follow(colleagueOwner, 'theorem', projectId, follow),
        });
        const before = legacyProjects.profile(colleagueOwner, colleagueId);
        const edit = {
          requestId: 'default-edit-profile',
          expectedRevision: before.revision,
          displayName: before.displayName,
          bio: 'Updated without the compatibility socket.',
        };
        assert.deepEqual(await assetJson(await write(base + '/api/research/profile', 'PUT', edit)), {
          item: legacyProjects.saveProfile(colleagueOwner, edit),
        });
        assert.equal(
          legacyProjects.collaborationInbox(colleagueOwner).items.find(item => item.id === itemId)?.read,
          true,
        );

        const overviewUrl = base + '/api/research/overview';
        assert.deepEqual(
          await assetJson(await fetch(overviewUrl, { headers: browser })),
          JSON.parse(JSON.stringify(researchOverview(legacyProjects, colleagueOwner))),
        );
        assert.deepEqual(await assetJson(await fetch(overviewUrl)), { projects: [], notifications: [] });

        const projectUrl = projects + '/' + projectId;
        assert.deepEqual(
          await assetJson(await fetch(projects + '?field=logic')),
          legacyProjects.list('public', { field: 'logic' }),
        );
        assert.deepEqual(
          await assetJson(await fetch(projectUrl + '/activity')),
          legacyProjects.activity('public', projectId),
        );
        assert.deepEqual(await assetJson(await fetch(projectUrl + '/collaboration')), {
          item: legacyProjects.collaboration('public', projectId),
        });
        const create = { requestId: 'compatibility-project', title: 'Private project with no dispatcher HTTP' };
        const created = await assetJson<{ item: { id: string; revision: number } }>(
          await write(projects, 'POST', create),
          201,
        );
        compatibilityProjectId = created.item.id;
        assert.deepEqual(created.item, legacyProjects.create(colleagueOwner, create));
        const ownedProject = projects + '/' + compatibilityProjectId;
        const version = {
          requestId: 'compatibility-project-version',
          expectedRevision: created.item.revision,
          statement: 'A true proposition',
          source: 'theorem fixture : True := by trivial',
          environment: 'standard',
        };
        const versioned = await assetJson(await write(ownedProject + '/versions', 'POST', version), 201);
        assert.deepEqual(await assetJson(await write(ownedProject + '/versions/', 'POST', version), 201), versioned);
        assert.deepEqual(await assetJson(await fetch(ownedProject, { headers: browser })), versioned);
        assert.deepEqual(versioned, { item: legacyProjects.detail(colleagueOwner, compatibilityProjectId) });
        assert.equal((await fetch(ownedProject)).status, 404);
        const feedback = {
          requestId: 'compatibility-project-discussion',
          kind: 'discussion',
          text: 'Keep the first statement version.',
        };
        const discussion = await assetJson(await write(ownedProject + '/feedback', 'POST', feedback), 201);
        assert.deepEqual(await assetJson(await write(ownedProject + '/feedback', 'POST', feedback), 201), discussion);
        assert.deepEqual(await assetJson(await fetch(ownedProject + '/feedback', { headers: browser })), {
          items: legacyProjects.detail(colleagueOwner, compatibilityProjectId).feedback,
        });
        assert.equal((await write(ownedProject + '/feedback', 'POST', { ...feedback, text: 'Changed' })).status, 409);
        const personalProblems = base + '/api/research/personal/problems';
        const personalProblem = personalProblems + '?projectId=' + compatibilityProjectId;
        const organize = {
          requestId: 'compatibility-personal-problem',
          expectedRevision: 0,
          pinned: true,
          status: 'parked',
          tags: [' proof ', 'proof'],
          nextNote: 'Return to the first version.',
        };
        const savedProblem = await assetJson<{ item: { revision: number; tags: string[] } }>(
          await write(personalProblem, 'PUT', organize),
        );
        assert.equal(savedProblem.item.revision, 1);
        assert.deepEqual(savedProblem.item.tags, ['proof']);
        assert.deepEqual(await assetJson(await write(personalProblem, 'PUT', organize)), savedProblem);
        assert.deepEqual(await assetJson(await fetch(personalProblems, { headers: browser })), {
          items: [savedProblem.item],
        });
        assert.equal((await fetch(personalProblem)).status, 401);
        const { item: draft } = await assetJson<{ item: ResearchAsset }>(
          await write(libraryUrl, 'POST', {
            requestId: 'default-create-skill',
            name: 'Default workbench Skill draft',
            type: 'skill',
            content: { instructions: 'Check the theorem statement before choosing tactics.' },
          }),
          201,
        );
        const url = libraryUrl + '/' + draft.id;
        const { item: edited } = await assetJson<{ item: ResearchAsset }>(
          await write(url, 'PATCH', {
            requestId: 'default-edit-skill',
            expectedRevision: draft.revision,
            name: 'Default workbench reviewed Skill',
          }),
        );
        assert.equal(edited.name, 'Default workbench reviewed Skill');
        const published = await publish(url, 'v1', 'public');
        const privateRelease = await publish(url, 'v2', 'private');
        assert.equal((await fetch(url + '/releases/v1')).status, 200);
        assert.equal((await fetch(url + '/releases/v2')).status, 404);
        const comparison = url + '/compare?from=v1&to=v2';
        assert.equal((await fetch(comparison)).status, 404);
        const expectedComparison = {
          item: compareResearchReleases(
            assets.release(colleagueOwner, draft.id, 'v1'),
            assets.release(colleagueOwner, draft.id, 'v2'),
          ),
        };
        assert.deepEqual(
          await assetJson(await fetch(comparison, { headers: browser })),
          JSON.parse(JSON.stringify(expectedComparison)),
        );
        const follows = base + '/api/research/asset-follows';
        const assetFollow = { requestId: 'default-follow-skill', following: true, version: 'v1' };
        const followed = await assetJson<{ updates: { toVersion: string }[] }>(
          await write(follows + '/' + draft.id, 'POST', assetFollow),
        );
        assert.deepEqual(
          followed,
          JSON.parse(JSON.stringify(legacyCollections.follow(colleagueOwner, draft.id, follow))),
        );
        assert.deepEqual(
          followed.updates.map(update => update.toVersion),
          ['v2'],
        );
        const mark = { ...assetFollow, requestId: 'default-mark-skill', readVersion: 'v2' };
        assert.deepEqual(await assetJson(await write(follows + '/' + draft.id, 'POST', mark)), {
          ...followed,
          updates: [],
        });
        return { draft, published, privateRelease };
      });
      const url = libraryUrl + '/' + draft.id;
      const profileUrl = base + '/api/research/people/' + colleagueId;
      const feedUrl = base + '/api/research/feed';
      const profile = async (viewer?: typeof browser) =>
        (
          await assetJson<{ item: ResearcherProfile & { contributions: ResearchContribution[] } }>(
            await fetch(profileUrl, { headers: viewer }),
          )
        ).item;
      const feed = async (viewer?: typeof browser) =>
        (await assetJson<ResearchPage<ResearchActivity>>(await fetch(feedUrl, { headers: viewer }))).items;
      const versions = (items: (ResearchContribution | ResearchActivity)[]) =>
        items
          .filter(item => item.assetId === draft.id)
          .map(item => item.assetVersion)
          .sort();
      const ownProfile = await profile(browser);
      const editedProfile = await write(base + '/api/research/profile', 'PUT', {
        requestId: 'default-update-profile',
        expectedRevision: ownProfile.revision,
        displayName: ownProfile.displayName,
        bio: 'Existing profile can be edited after native publication.',
        visibility: 'public',
      });
      await assetJson(editedProfile);
      assert.equal((await profile(browser)).bio, 'Existing profile can be edited after native publication.');
      assert.deepEqual(versions((await profile()).contributions), ['v1']);
      assert.deepEqual(versions((await profile(browser)).contributions), ['v1', 'v2']);
      assert.deepEqual(versions(await feed()), ['v1']);
      assert.deepEqual(versions(await feed(browser)), ['v1', 'v2']);
      await withoutBackend(socketDir, async () => {
        const { item: current } = await assetJson<{ item: ResearchAsset }>(await fetch(url, { headers: browser }));
        const { item: withdrawn } = await assetJson<{ item: ResearchAsset }>(
          await write(url + '/releases/v1/withdraw', 'POST', {
            requestId: 'default-withdraw-skill',
            expectedRevision: current.revision,
          }),
        );
        assert.equal(withdrawn.releases.find(release => release.version === 'v1')?.withdrawn, true);
        assert.equal((await fetch(url + '/releases/v1')).status, 404);
      });
      assert.deepEqual(versions((await profile()).contributions), []);
      assert.deepEqual(versions((await profile(browser)).contributions), ['v2']);
      assert.deepEqual(versions(await feed()), []);
      assert.deepEqual(versions(await feed(browser)), ['v2']);
      await withoutBackend(socketDir, async () => {
        const directory = base + '/api/research/people';
        const query = { q: 'Colleague', limit: 1 };
        const directoryUrl = directory + '?' + new URLSearchParams({ q: query.q, limit: String(query.limit) });
        assert.deepEqual(await assetJson(await fetch(directoryUrl)), legacyProjects.directory('public', query));
        const expected = legacyProjects.profile(colleagueOwner, colleagueId);
        assert.deepEqual(await profile(browser), expected);
        assert.deepEqual(await assetJson(await fetch(profileUrl + '/activity', { headers: browser })), {
          items: expected.contributions,
        });
        const sessionUrl = base + '/api/research/session';
        assert.deepEqual(await assetJson(await fetch(sessionUrl, { headers: browser })), {
          authenticated: true,
          researcherId: colleagueId,
          profile: expected,
        });
        assert.deepEqual(await assetJson(await fetch(sessionUrl)), {
          authenticated: false,
          researcherId: null,
          profile: null,
        });
        assert.deepEqual(await assetJson(await fetch(feedUrl)), legacyProjects.feed('public'));
        assert.deepEqual(
          await assetJson(await fetch(feedUrl + '?limit=1', { headers: browser })),
          legacyProjects.feed(colleagueOwner, { limit: 1 }),
        );
        assert.deepEqual(
          await assetJson(await fetch(feedUrl + '?field=logic', { headers: browser })),
          legacyProjects.feed(colleagueOwner, { field: 'logic' }),
        );
        assert.deepEqual(
          await assetJson(await fetch(base + '/api/research/notifications?limit=1', { headers: browser })),
          legacyProjects.notifications(colleagueOwner, { limit: 1 }),
        );
        const ownedMath = assets.list(colleagueOwner).find(asset => asset.editable && asset.type === 'mathematics');
        const release = ownedMath?.release;
        assert(release?.mathematics);
        const collections = base + '/api/research/collections';
        const createInput = { requestId: 'legacy-folder', title: 'Saved Lean library' };
        const folder = legacyCollections.create(colleagueOwner, createInput);
        assert.deepEqual(await assetJson(await write(collections, 'POST', createInput), 201), { item: folder });
        const folderUrl = collections + '/' + folder.id;
        const itemInput = {
          requestId: 'bookmark-lean-library',
          expectedRevision: folder.revision,
          target: { kind: 'release', assetId: release.assetId, version: release.version },
          note: 'Use the fixed checked version.',
        };
        assert.equal((await write(folderUrl + '/items', 'POST', { ...itemInput, expectedRevision: 200 })).status, 409);
        const saved = await assetJson<{ item: { revision: number; items: { id: string }[] } }>(
          await write(folderUrl + '/items', 'POST', itemInput),
        );
        assert.deepEqual(saved.item, legacyCollections.saveItem(colleagueOwner, folder.id, itemInput));
        const prepare = {
          expectedRevision: saved.item.revision,
          itemIds: [saved.item.items[0]!.id],
          environment: release.mathematics.environment,
        };
        assert.deepEqual(await assetJson(await write(folderUrl + '/prepare', 'POST', prepare)), {
          item: legacyCollections.prepare(colleagueOwner, folder.id, prepare),
        });
        const deleted = await write(base + '/api/auth/account', 'DELETE', { email: colleague.email });
        assert.deepEqual(await assetJson(deleted), { deleted: true });
      });
      assert.equal((await fetch(profileUrl)).status, 404);
      assert.equal(storage.getRecord(['research', 'projects', compatibilityProjectId + '.json']), undefined);
      assert.equal(storage.getRecord(['research', 'assets', draft.id, 'asset.json']), undefined);
      for (const publication of [published, privateRelease])
        assert.equal(storage.getRecord(['research', 'publications', publication.id + '.json']), undefined);
      assert(storage.getRecord(['research', 'assets', library.assetId, 'asset.json']));
    },
    {},
    'compatibility',
  );

  const survivors = legacyProjects.create(owner, { requestId: 'deletion-survivor', title: 'Remaining project' });
  let revision = survivors.revision;
  const nativeDeletions = [false, true].map((deletionPending, index) => {
    const login = `native-deletion-${index}@example.org`;
    const target = { ...account, email: login, id: `native-deletion-${index}`, deletionPending };
    const filename = digest(login) + '.json';
    storage.saveRecord(['accounts', filename], target);
    storage.saveRecord(['passwords', filename], passwordRecord);
    const sessionId = digest(`native-deletion-session-${index}`);
    const csrf = digest(`native-deletion-csrf-${index}`);
    storage.saveSession({ id: sessionId, csrf, account: target, touchedAt: Date.now() });
    const targetOwner = 'account:' + target.id;
    const researcher = legacyProjects.identity(targetOwner);
    legacyProjects.saveProfile(targetOwner, {
      requestId: 'native-deletion-profile',
      expectedRevision: 0,
      displayName: 'Disposable fixture account',
      visibility: 'public',
    });
    const owned = legacyProjects.create(targetOwner, {
      requestId: 'native-deletion-project',
      title: 'Disposable fixture project',
    });
    revision = legacyProjects.setMember(owner, survivors.id, researcher, {
      requestId: `native-deletion-member-${index}`,
      expectedRevision: revision,
      role: 'collaborator',
      confirmMembersVisibility: true,
    }).revision;
    return { filename, login, sessionId, csrf, projectId: owned.id, researcher, pending: deletionPending };
  });
  await workbench(
    async base => {
      const fresh = nativeDeletions[0]!;
      const client = { cookie: 'theoremos_session=' + fresh.sessionId };
      const remove = (confirmation: string, csrf = fresh.csrf) =>
        fetch(base + '/api/auth/account', {
          method: 'DELETE',
          headers: { ...client, 'x-csrf-token': csrf, 'content-type': 'application/json' },
          body: JSON.stringify({ email: confirmation }),
        });
      assert.equal((await remove('different@example.org')).status, 400);
      assert.equal((await remove(fresh.login, 'invalid')).status, 403);
      const removed = await remove(fresh.login);
      assert.deepEqual(await assetJson(removed), { deleted: true });
      assert.equal(removed.headers.getSetCookie().filter(cookie => cookie.includes('Max-Age=0')).length, 2);
      for (const fixture of nativeDeletions) {
        if (fixture.pending) await until(() => !storage.getRecord(['accounts', fixture.filename]));
        assert.equal(storage.getRecord(['accounts', fixture.filename]), undefined);
        assert.equal(storage.getRecord(['passwords', fixture.filename]), undefined);
        assert.equal(storage.getSession(fixture.sessionId), undefined);
        assert.equal(storage.getRecord(['research', 'projects', fixture.projectId + '.json']), undefined);
        assert.equal((await fetch(base + '/api/research/people/' + fixture.researcher)).status, 404);
      }
      const remaining = legacyProjects.detail(owner, survivors.id);
      assert.equal(remaining.revision, revision + nativeDeletions.length);
      assert.deepEqual(remaining.members, []);
      assert.equal((await fetch(base + '/api/runs', { headers: client })).status, 401);
    },
    { THEOREMOS_WEB_ALLOWLIST: [email, ...nativeDeletions.map(({ login }) => login)].join(',') },
  );
  const suspensionTarget = { ...colleague, id: 'workbench-suspension-target', email: 'suspend-fixture@example.org' };
  const suspensionFile = digest(suspensionTarget.email) + '.json';
  storage.saveRecord(['accounts', suspensionFile], suspensionTarget);
  storage.saveRecord(['passwords', suspensionFile], passwordRecord);
  await workbench(
    async base => {
      const signIn = async (loginEmail: string) => {
        const pending = await fetch(base + '/api/session');
        const login = await fetch(base + '/api/auth/password/login', {
          method: 'POST',
          headers: {
            cookie: pending.headers.getSetCookie()[0]!.split(';')[0]!,
            'x-csrf-token': (await pending.json()).csrfToken,
            'content-type': 'application/json',
          },
          body: JSON.stringify({ email: loginEmail, password }),
        });
        assert.equal(login.status, 200, await login.clone().text());
        const cookie = login.headers
          .getSetCookie()
          .find(value => value.startsWith('theoremos_session='))!
          .split(';')[0]!;
        const session = await assetJson<{ csrfToken: string }>(
          await fetch(base + '/api/session', { headers: { cookie } }),
        );
        return { cookie, 'x-csrf-token': session.csrfToken, 'content-type': 'application/json' };
      };
      const admin = await signIn(email);
      const member = await signIn(suspensionTarget.email);
      const patchAccount = (suspended: boolean, headers = admin) =>
        fetch(base + '/api/admin/accounts', {
          method: 'PATCH',
          headers,
          body: JSON.stringify({ login: suspensionTarget.email, suspended }),
        });
      assert.equal((await patchAccount(true, member)).status, 403);

      const start = await fetch(base + '/api/runs', {
        method: 'POST',
        headers: member,
        body: JSON.stringify({
          requestId: 'native-account-suspension',
          task: 'Local fixture for account suspension',
          source: 'theorem fixture : True := by trivial',
          environment: 'standard',
          providerId: 'sub2api',
          apiKey: 'fixture-local-only',
          model: 'deepseek-flash',
          effort: 'high',
          coordination: 'independent',
          workers: 1,
          nativeTeamCapacity: 2,
        }),
      });
      const { run } = await assetJson<{ run: { id: string } }>(start, 201);
      await until(() => fs.existsSync(dispatched) && fs.readFileSync(dispatched, 'utf8').includes(run.id));
      await assetJson(await patchAccount(true));
      assert.equal(storage.getRun(`account:${suspensionTarget.id}`, run.id)?.status, 'cancelled');
      assert.equal((await fetch(base + '/api/runs', { headers: member })).status, 401);
      await assetJson(await patchAccount(false));
      assert.equal((await fetch(base + '/api/runs', { headers: member })).status, 401);
    },
    { THEOREMOS_WEB_ADMINS: email, THEOREMOS_WEB_ALLOWLIST: suspensionTarget.email },
  );
  const anonymousData = path.join(root, 'anonymous-data');
  const anonymousStorage = new WebStorage(anonymousData);
  const anonymousOwner = digest('expired-anonymous-session');
  anonymousStorage.saveSession({
    id: anonymousOwner,
    csrf: digest('expired-anonymous-csrf'),
    touchedAt: Date.now() - 120_000,
  });
  const anonymousProject = new WebResearchProjects(anonymousStorage).create(anonymousOwner, {
    requestId: 'expired-anonymous-project',
    title: 'Disposable anonymous project',
  });
  await workbench(
    async base => {
      assert.equal((await fetch(base + '/api/session')).status, 200);
      assert.equal(anonymousStorage.getSession(anonymousOwner), undefined);
      assert.equal(anonymousStorage.getRecord(['research', 'projects', anonymousProject.id + '.json']), undefined);
    },
    {
      THEOREMOS_WEB_AUTH: 'none',
      THEOREMOS_WEB_DATA_ROOT: anonymousData,
      THEOREMOS_WEB_SESSION_TTL_SECONDS: '60',
    },
  );
  console.log(
    'The default Rust workbench passed login, profile edits, library publication and usage, project collaboration, proof dispatch and cancellation, and account suspension and deletion without Bun or Node. Compatibility mode passed research reads, project and asset writes, and account record cleanup with the compatibility HTTP socket offline.',
  );
} finally {
  fs.rmSync(root, { recursive: true, force: true });
}
