import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import { createServer, type RequestListener } from 'node:http';
import { createServer as createHttpsServer } from 'node:https';
import os from 'node:os';
import path from 'node:path';
import { createInterface } from 'node:readline';
import { parseWorkerMessage } from '../apps/web/runner';
import { formalizationCompiledCandidate, formalizationCompiledCandidateDigest } from '../src/math/formalization';
import { LIBRARY_PACK_SCHEMA } from '../src/math/libraryPacks';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { readMathAgentSkill } from '../src/runtime/agentSkills';
import { writeLibraryCatalog } from '../src/solver/libraryCatalog';
import { personalExpertCardsDigest } from '../src/solver/personalExperts';
import { buildTheoremKnowledge, validateTheoremKnowledge } from '../src/solver/theoremKnowledge';
import { nativeTlsFixture } from '../tests/helpers/nativeTlsFixture';
import { webDirectFormalizationEvidence, webFormalizationStatement } from '../tests/helpers/webFormalizationFixture';

const temp = process.env.TMPDIR || '/data/lzh/default-storage/tmp';
const libraryOnly = process.argv.includes('--library');
const packages = process.env.THEOREMOS_TEST_LEAN436_PACKAGES;
if (libraryOnly) assert(packages, 'Set THEOREMOS_TEST_LEAN436_PACKAGES to a built Lean 4.36 package tree');
const root = fs.realpathSync(fs.mkdtempSync(path.join(fs.existsSync(temp) ? temp : os.tmpdir(), 'tmos-web-')));
const secret = 'disposable-web-proof-key';
const proof = 'theorem webFixture (n : Nat) : 0 + n = n := by exact Nat.zero_add n\n';
const source = proof.replace('by exact Nat.zero_add n', 'by sorry');
const expert = {
  assetId: 'fixture-expert',
  version: 'v1',
  digest: 'd'.repeat(64),
  name: 'Fixture expert',
  summary: 'Advisory fixture notes',
  knowledge: 'Private fixture knowledge',
};
const archivedName = 'fixtureHistoricalIdentity';
const archivedSource = `theorem ${archivedName} (n : Nat) : n + 0 = n := Nat.add_zero n\n`;
const knowledgeCatalog = buildTheoremKnowledge([
  {
    name: archivedName,
    file: 'Submission.lean',
    files: { 'Submission.lean': archivedSource },
    description: 'Saved identity for catalog retrieval',
    type: 'forall (n : Nat), n + 0 = n',
    typeKind: 'closed-task-type',
    kind: 'lemma',
    premises: [],
    dependencies: { statement: [], proof: [], tasks: [], coverage: 'recorded' },
    provenance: {
      kind: 'solver-check',
      problemId: 'fixture-history',
      source: 'fixture.json',
      sourceDigest: mathDigest(archivedSource),
      receiptIds: [],
    },
  },
]);
const knowledgeDigest = mathDigest(canonicalMathJson(knowledgeCatalog) + '\n');
let modelCalls = 0;
let httpsCalls = 0;
let gatewayError: unknown;
const fixtureModel = 'fixture/https-model';
const serve =
  (model: string): RequestListener =>
  async (request, response) => {
    try {
      const api = model === fixtureModel ? '/custom/v1' : '/v1';
      if (request.method === 'HEAD' && request.url === api + '/models') {
        response.writeHead(200).end();
        return;
      }
      assert.equal(request.method, 'POST');
      assert.equal(request.url, api + '/responses');
      assert.equal(request.headers.authorization, `Bearer ${secret}`);
      const chunks: Buffer[] = [];
      for await (const chunk of request) chunks.push(chunk);
      const body = JSON.parse(Buffer.concat(chunks).toString());
      assert.equal(body.model, model);
      if (model === fixtureModel) {
        assert.equal(body.reasoning.effort, 'medium');
        httpsCalls++;
      } else modelCalls++;
      response.writeHead(200, { 'content-type': 'text/event-stream' });
      response.end(
        'event: response.completed\ndata: ' +
          JSON.stringify({
            type: 'response.completed',
            response: { status: 'completed', usage: { input_tokens: 3, output_tokens: 1, total_tokens: 4 } },
          }) +
          '\n\n',
      );
    } catch (error) {
      gatewayError = error;
      response.writeHead(500).end();
    }
  };
const gateway = createServer(serve('deepseek-flash'));
let https: ReturnType<typeof createHttpsServer> | undefined;

try {
  gateway.listen(0, '127.0.0.1');
  await once(gateway, 'listening');
  const address = gateway.address();
  assert(address && typeof address === 'object');
  const { cert, key, ca } = nativeTlsFixture(root);
  https = createHttpsServer({ cert: fs.readFileSync(cert), key: fs.readFileSync(key) }, serve(fixtureModel));
  https.listen(0, '127.0.0.1');
  await once(https, 'listening');
  const httpsAddress = https.address();
  assert(httpsAddress && typeof httpsAddress === 'object');
  const binary = path.join(root, 'bin', 'theorem-os');
  const home = path.join(root, 'home');
  const scratch = path.join(root, 'scratch');
  const tools = path.join(root, 'tools');
  for (const dir of [path.dirname(binary), home, scratch, tools]) fs.mkdirSync(dir);
  const programs = ['bwrap', 'env', 'git', 'mkdir', 'sh'];
  if (libraryOnly) {
    const fuse = ['/usr/bin/snapfuse', '/usr/bin/squashfuse'].find(file => fs.existsSync(file));
    assert(fuse, 'Install snapfuse or squashfuse for the Mathlib fixture');
    programs.push(path.basename(fuse), 'mksquashfs', 'fusermount3');
  }
  for (const tool of programs) {
    fs.symlinkSync(`/usr/bin/${tool}`, path.join(tools, tool));
  }
  fs.copyFileSync(process.env.THEOREMOS_TEST_CLI ?? path.resolve('target/release/theorem-os'), binary);
  const elan = process.env.ELAN_HOME ?? path.join(os.homedir(), '.elan');
  const lean = path.join(elan, 'toolchains/leanprover--lean4---v4.36.0');
  const env = {
    PATH: `${path.join(lean, 'bin')}:${tools}`,
    ELAN_HOME: elan,
    HOME: home,
    TMPDIR: scratch,
    DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS: lean,
    THEOREMOS_WORKER_BUILD_NATIVE: path.join(root, 'build.json'),
  };
  execFileSync('/bin/sh', ['-c', '! command -v bun && ! command -v node'], { env });
  fs.writeFileSync(
    env.THEOREMOS_WORKER_BUILD_NATIVE,
    execFileSync(binary, ['build', '--native-only', '--state-root', path.join(root, 'build')], { cwd: root, env }),
  );
  const formalization = webDirectFormalizationEvidence({
    id: randomUUID(),
    original: webFormalizationStatement,
    environment: 'standard',
    model: 'deepseek-flash',
    effort: 'high',
    apiKey: secret,
    reviewMode: 'direct',
    provider: { id: 'sub2api', name: 'Disposable fixture', baseUrl: `http://127.0.0.1:${address.port}/v1` },
    maxRunSeconds: 60,
    maxTotalTokens: 0,
    maxRounds: 1,
    maxPlanningRounds: 0,
    reviewers: 2,
  });
  const compiledFormalization = formalizationCompiledCandidate(formalization);
  const libraryModule = (name: string, source: string) => {
    const file = 'Submission/Library/FixtureLibrary/' + name + '.lean';
    return { file, source, origin: { kind: 'upstream' as const, repository: 'fixture', commit: 'a'.repeat(40), file } };
  };
  const installed = libraryModule(
    'Existing',
    'namespace FixtureLibrary\ntheorem existing : True := True.intro\nend FixtureLibrary\n',
  );
  const dependency = libraryModule(
    'Shift',
    'namespace FixtureLibrary\ndef shift (n : Nat) := 1 + n\nend FixtureLibrary\n',
  );
  const requested = libraryModule(
    'Exchange',
    'import Submission.Library.FixtureLibrary.Shift\n' +
      'namespace FixtureLibrary\ntheorem exchange (n : Nat) : n + 1 = shift n := Nat.add_comm n 1\nend FixtureLibrary\n',
  );
  const release = libraryOnly
    ? writeLibraryCatalog(path.join(root, 'release'), {
        id: 'fixture/rust-web-library',
        revision: 'v1',
        environment: 'mathlib',
        packs: [{ schema: LIBRARY_PACK_SCHEMA, modules: [installed, dependency, requested] }],
      })
    : undefined;

  for (const mode of release
    ? ['library-solo', 'library-team']
    : [
        'independent',
        'disconnect',
        'compiled-team',
        'https-solo',
        'confirmed',
        'changed-binding',
        'changed-continuation',
        'changed-knowledge',
      ]) {
    const libraryRun = mode === 'library-solo' || mode === 'library-team';
    const team = mode === 'compiled-team' || mode === 'library-team';
    const approval = mode === 'compiled-team';
    const httpsSolo = mode === 'https-solo';
    const disconnected = mode === 'disconnect';
    const compiled = approval || mode === 'changed-binding';
    const bound = compiled || mode === 'confirmed';
    const changed = mode === 'changed-binding';
    const changedContinuation = mode === 'changed-continuation';
    const changedKnowledge = mode === 'changed-knowledge';
    const withKnowledge = mode === 'independent' || approval || libraryRun || changedKnowledge;
    const previousSource = '-- Fixture carryover research note\n' + source;
    const previousDigest = createHash('sha256').update(previousSource).digest('hex');
    const continueFrom =
      approval || changedContinuation
        ? {
            runId: randomUUID(),
            taskId: 'goal',
            commit: 'a'.repeat(40),
            label: 'Previous attempt',
            sourceDigest: 'c'.repeat(64),
          }
        : undefined;
    const libraryGoal = 'theorem webLibrary (n : Nat) : n + 1 = 1 + n := by ';
    const statement = libraryRun ? libraryGoal + 'sorry\n' : bound ? formalization.candidate.source : source;
    const expectedProof = libraryRun
      ? 'import Submission.Library.FixtureLibrary.Exchange\n\n' + libraryGoal + 'exact FixtureLibrary.exchange n\n'
      : bound
        ? statement.replace('by sorry', 'by exact Nat.add_comm n 1')
        : proof;
    const work = fs.mkdtempSync(path.join(root, 'work-'));
    const journal = fs.mkdirSync(path.join(work, 'journal'), { recursive: true })!;
    const candidate = path.join(work, 'proof.lean');
    fs.writeFileSync(candidate, expectedProof);
    const executable = path.join(work, 'codex');
    const fixtureName = `native-${team ? 'team' : 'independent'}-peer.py`;
    const fixture = path.join(work, fixtureName);
    // The team sandbox may hide a checkout under the runner's home directory.
    fs.copyFileSync(path.resolve('tests/fixtures', fixtureName), fixture);
    if (libraryRun) {
      const libraryPeer = 'native-library-request.py';
      fs.copyFileSync(path.resolve('tests/fixtures', libraryPeer), path.join(work, libraryPeer));
    }
    fs.writeFileSync(
      executable,
      '#!/bin/sh\n' +
        'export FIXTURE_WEB_ACTIVITY_SECRET=' +
        secret +
        '\n' +
        (approval
          ? `export FIXTURE_TEAM_SUB2API=1 FIXTURE_TEAM_LEAN_CHECK=1 FIXTURE_TEAM_APPROVAL=1 FIXTURE_TEAM_PROFILE=1 FIXTURE_TEAM_CONTINUATION=1 FIXTURE_TEAM_PLAN_TARGETS=${compiledFormalization.targets[0]!.name}\n`
          : '') +
        (libraryRun
          ? 'export FIXTURE_LIBRARY_REQUEST=1 FIXTURE_TEAM_SUB2API=1 FIXTURE_TEAM_LEAN_CHECK=1 FIXTURE_TEAM_LEAN_CHECK_SECONDS=90\n'
          : '') +
        (disconnected ? `export FIXTURE_TURN_READY="${work}/turn-ready"\n` : '') +
        (httpsSolo ? 'export FIXTURE_HTTPS_MODEL=1\n' : '') +
        (withKnowledge ? `export FIXTURE_KNOWLEDGE_ENTRY=${knowledgeCatalog.entries[0]!.id}\n` : '') +
        `export ${team ? 'FIXTURE_TEAM_PROOF' : 'FIXTURE_REPLAY_PROOF'}="${candidate}"\nexec /usr/bin/python3 "${fixture}" "$@"\n`,
      { mode: 0o700 },
    );
    const id = randomUUID();
    const workerEnv = {
      ...env,
      THEOREMOS_WORKER_ROOT: work,
      THEOREMOS_WORKER_JOURNAL: journal,
      THEOREMOS_WORKER_CONTROL: '1',
      THEOREMOS_WORKER_DISCONNECT_GRACE_MS: disconnected ? '1000' : '30000',
      ...(httpsSolo ? { SSL_CERT_FILE: ca } : {}),
      ...(release && packages
        ? {
            DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS: fs.realpathSync(packages),
            THEOREMOS_WEB_PROOF_CACHE_DIR:
              process.env.THEOREMOS_TEST_MATHLIB_IMAGE_CACHE ?? path.join(root, 'mathlib-cache'),
            THEOREMOS_LIBRARY_CATALOG: release.file,
            THEOREMOS_LIBRARY_CATALOG_SHA256: release.digest,
            THEOREMOS_AGENT_LIBRARY_CATALOG: release.file,
          }
        : {}),
    };
    const worker = spawn(binary, ['__web-proof-worker'], {
      cwd: root,
      env: workerEnv,
      timeout: libraryRun ? 1_200_000 : 120_000,
    });
    worker.stdin.on('error', () => {});
    const heartbeat = setInterval(() => worker.stdin.write('\n'), disconnected ? 200 : 2_000);
    const closed = once(worker, 'close');
    const lines = createInterface({ input: worker.stdout, crlfDelay: Infinity });
    const command = (input: object) =>
      JSON.parse(
        execFileSync(binary, ['__web-proof-command'], {
          cwd: root,
          env: workerEnv,
          input: JSON.stringify(input),
          timeout: 10_000,
          encoding: 'utf8',
        }),
      );
    let stdout = '';
    let stderr = '';
    worker.stdout.setEncoding('utf8').on('data', chunk => (stdout += chunk));
    worker.stderr.setEncoding('utf8').on('data', chunk => (stderr += chunk));
    worker.stdin.write(
      JSON.stringify({
        id,
        observationSourceRefs: true,
        input: {
          task: 'Prove the frozen equality.',
          source: statement,
          environment: libraryRun ? 'mathlib' : 'standard',
          providerId: httpsSolo ? 'openai' : 'sub2api',
          apiKey: secret,
          model: httpsSolo ? fixtureModel : 'deepseek-flash',
          effort: httpsSolo ? 'medium' : 'high',
          workers: 1,
          coordination: 'independent',
          maxRunSeconds: libraryRun ? 600 : 60,
          maxTurns: libraryRun ? 4 : 3,
          ...(libraryRun ? { maxTotalTokens: 20 } : {}),
          ...(continueFrom ? { continueFrom } : {}),
          ...(withKnowledge ? { knowledgeDigest: changedKnowledge ? '0'.repeat(64) : knowledgeDigest } : {}),
          ...(httpsSolo ? { researchMode: 'skill', skillLoading: 'file' } : {}),
          ...(team
            ? {
                nativeTeamCapacity: 2,
                researchMode: 'skill',
                ...(approval ? { planApproval: true, nativeTeamPreferredProfiles: ['D064'] } : {}),
              }
            : {}),
          ...(bound ? { formalizationId: changed ? randomUUID() : formalization.request.problemId } : {}),
        },
        ...(compiled ? { compiledFormalization } : mode === 'confirmed' ? { formalization } : {}),
        ...(withKnowledge ? { knowledgeCatalog } : {}),
        ...(approval ? { researchConfiguration: { personalExperts: [expert] } } : {}),
        ...(libraryRun
          ? { researchConfiguration: { libraryPack: { schema: LIBRARY_PACK_SCHEMA, modules: [installed] } } }
          : {}),
        ...(continueFrom
          ? {
              continuationSourceSha256: previousDigest,
              continuation: {
                ...continueFrom,
                file: 'Submission.lean',
                source: changedContinuation ? previousSource + '-- Changed bytes\n' : previousSource,
              },
            }
          : {}),
        provider: {
          id: httpsSolo ? 'openai' : 'sub2api',
          baseUrl: httpsSolo
            ? `https://127.0.0.1:${httpsAddress.port}/custom/v1`
            : `http://127.0.0.1:${address.port}/v1`,
          harness: 'codex',
          execution: { executable },
        },
      }) + '\n',
    );
    const stream = { runId: id, sources: new Map<string, string>() };
    const messages = [];
    let approvedVersion: string | undefined;
    try {
      for await (const line of lines) {
        const message = parseWorkerMessage(line, stream);
        assert(message, `Workbench rejected ${mode} message: ${line.slice(0, 1000)}`);
        messages.push(message);
        if (message.type !== 'progress') continue;
        if (disconnected && message.event === 'turn_started') {
          clearInterval(heartbeat);
          worker.stdin.end();
        }
        if (approval && message.event === 'plan_approval_wait_started') {
          const capture = command({ type: 'capture' });
          assert.equal(capture.status, 'captured', JSON.stringify(capture));
          const observed = parseWorkerMessage(
            JSON.stringify({ type: 'observation', observation: capture.observation, sourceBlobs: capture.sourceBlobs }),
            { runId: id, sources: new Map() },
          );
          assert(observed?.type === 'observation');
          assert.equal(observed.observation.inspection.planApproval?.status, 'pending');
          assert.equal(observed.observation.inspection.nativeTeam?.memberCount, 0);
          approvedVersion = observed.observation.inspection.planApproval?.planVersion;
          assert(approvedVersion);
          const approve = (planVersion: string) =>
            command({ type: 'plan-approval', approval: { id: 'web-approval', planVersion } });
          assert.equal(approve('stale').reason, 'math_plan_approval_version_conflict');
          assert.equal(approve(approvedVersion).status, 'queued');
          assert.equal(approve(approvedVersion).status, 'already_queued');
        }
      }
    } finally {
      clearInterval(heartbeat);
      worker.stdin.end();
    }
    const [status] = await closed;
    if (gatewayError) throw gatewayError;
    assert(!stdout.includes(secret) && !stderr.includes(secret));
    const terminal = messages.at(-1);
    if (changed || changedContinuation || changedKnowledge) {
      assert.equal(status, 1, stdout + stderr);
      assert(terminal?.type === 'error', stdout + stderr);
      assert.deepEqual(terminal.failure, {
        kind: 'source',
        reason: changed
          ? 'math_web_formalization_binding_invalid'
          : changedContinuation
            ? 'math_web_continuation_binding_invalid'
            : 'math_knowledge_identity_changed',
      });
      assert(!fs.existsSync(path.join(work, 'active-run.json')), 'An invalid binding initialized a proof run');
      continue;
    }
    if (libraryRun && terminal?.type !== 'result') {
      const activeFile = path.join(work, 'active-run.json');
      if (fs.existsSync(activeFile)) {
        const active = JSON.parse(fs.readFileSync(activeFile, 'utf8'));
        const stateFile = active.output + '.runtime/state.json';
        for (const file of [active.output, stateFile]) {
          if (fs.existsSync(file)) {
            const record = JSON.parse(fs.readFileSync(file, 'utf8'));
            console.error(JSON.stringify({ file, error: record.error, reason: record.reason, phase: record.phase }));
          }
        }
      }
    }
    assert(terminal?.type === 'result', `${mode} exited before returning a result: ${stdout}${stderr}`);
    assert.equal(status, 0, stdout + stderr);
    if (disconnected) {
      assert.equal(terminal.result.report.reason, 'math_host_disconnected');
      assert.equal(terminal.result.report.completion_signal_valid, false);
      assert(!messages.some(message => message.type === 'catalog'));
    } else {
      if (terminal.result.status !== 'evaluated_passed') {
        const active = JSON.parse(fs.readFileSync(path.join(work, 'active-run.json'), 'utf8'));
        const saved = JSON.parse(fs.readFileSync(active.output + '.runtime/state.json', 'utf8'));
        const peerErrors = Array.from(
          new Bun.Glob('**/fixture-error.txt').scanSync({ cwd: work, absolute: true }),
          file => fs.readFileSync(file, 'utf8'),
        );
        assert.fail(
          JSON.stringify({
            mode,
            report: terminal.result.report,
            check: saved.check?.verification?.results,
            peerErrors,
          }),
        );
      }
      const actions = messages.flatMap(message => (message.type === 'action' ? [message.action] : []));
      assert(!stdout.includes('private fixture reasoning') && !stdout.includes('stale fixture turn'));
      const commentary = actions.filter(action => action.textSource === 'commentary');
      assert(
        commentary.every(
          action => action.kind === 'message' && action.phase === 'completed' && action.status === 'done',
        ),
      );
      const rendered = (role: string) => role + ' progress ./Submission.lean … [REDACTED] [REDACTED]';
      if (team) {
        const lead = commentary.find(action => action.text === rendered('Lead'));
        const member = commentary.find(action => action.text === rendered('Member'));
        assert.equal(lead?.workerId, 'lead', JSON.stringify(commentary));
        assert(member && member.workerId !== 'lead', JSON.stringify(commentary));
        assert.notEqual(lead?.itemId, member.itemId);
      } else {
        assert.equal(
          commentary.find(action => action.text === rendered('Solo'))?.workerId,
          'solver',
          JSON.stringify(commentary),
        );
        const plan = actions.find(action => action.kind === 'plan');
        assert.equal(plan?.textClipped, true);
        assert.equal(plan.text?.length, 32_768);
        assert(plan.text?.endsWith(' abc [R…'), JSON.stringify(plan.text?.slice(-10)));
      }
      assert(
        messages.some(message => message.type === 'progress' && message.event === 'evaluation_finished'),
        stdout,
      );
      assert.equal(terminal.result.proof, expectedProof);
      assert.equal(terminal.result.report.completion_signal_valid, true);
      const published = messages.findLast(message => message.type === 'catalog');
      assert(published?.type === 'catalog', `Missing knowledge catalog in ${mode}`);
      const catalog = validateTheoremKnowledge(published.catalog);
      assert(catalog.requiresFreshCheck);
      const entry = catalog.entries.find(entry => entry.kind === 'goal' && expectedProof.includes(entry.declaration));
      assert(entry, JSON.stringify(catalog.entries.map(entry => [entry.name, entry.kind])));
      const activeRecord = JSON.parse(fs.readFileSync(path.join(work, 'active-run.json'), 'utf8'));
      const final = JSON.parse(fs.readFileSync(activeRecord.output, 'utf8'));
      const evaluation = final.evaluator.verification.verification.results.find(
        (row: { theoremName: string }) => row.theoremName === entry.name,
      );
      assert(evaluation);
      assert(entry.provenance.some(origin => origin.receiptIds.includes(evaluation.receiptId)));
      assert.equal(catalog.contexts[entry.contextDigest]?.['Submission.lean'], mathDigest(expectedProof));
      assert.deepEqual(JSON.parse(fs.readFileSync(path.join(journal, 'catalog.json'), 'utf8')), {
        webRunId: id,
        messages: [published],
      });
      if (bound) {
        const active = JSON.parse(fs.readFileSync(path.join(work, 'active-run.json'), 'utf8'));
        const task = fs.readFileSync(path.join(active.directory, 'task.md'), 'utf8');
        assert(task.includes(formalization.request.statement));
        assert(task.includes(formalization.request.statementSha256));
        if (compiled) {
          assert(task.includes(formalizationCompiledCandidateDigest(compiledFormalization)));
          assert(task.includes('Natural-language meaning is still under independent review.'));
        } else {
          assert(task.includes('No independent semantic review was performed'));
        }
      }
      const observed = messages.filter(message => message.type === 'observation').at(-1);
      assert(observed?.type === 'observation');
      assert(
        observed.observation.sources.some(row => row.source === expectedProof),
        JSON.stringify(observed.observation.coverage),
      );
      if (approval) {
        assert(approvedVersion);
        assert.equal(observed.observation.inspection.planApproval?.status, 'approved');
        assert.equal(observed.observation.inspection.planApproval?.approvedVersion, approvedVersion);
        const configuration = observed.observation.inspection.configuration;
        assert.equal(configuration.researchMode, 'skill');
        assert.deepEqual(configuration.researchSkill, {
          name: 'theoremos-research',
          digest: readMathAgentSkill(path.resolve('skills/theoremos-research/SKILL.md'), 'native').digest,
          loading: 'native',
        });
        assert.deepEqual(configuration.researchDelegation?.preferredProfiles, ['D064']);
        assert.equal(configuration.researchDelegation?.personalExperts?.digest, personalExpertCardsDigest([expert]));
        assert(!stdout.includes(expert.knowledge));
        const active = JSON.parse(fs.readFileSync(path.join(work, 'active-run.json'), 'utf8'));
        const saved = JSON.parse(fs.readFileSync(active.output + '.runtime/state.json', 'utf8'));
        assert.deepEqual(saved.agentTeam.workers[0].tasks[0].profileEvidence.loaded, ['D064', 'asset:fixture-expert']);
      }
      if (httpsSolo) {
        const configuration = observed.observation.inspection.configuration;
        assert.equal(configuration.researchMode, 'skill');
        assert.equal(configuration.researchSkill?.loading, 'file');
        assert.equal(terminal.result.report.tokenBudget?.reportedTotalTokens, 4);
      }
      if (libraryRun) {
        const restartIndex = messages.findIndex(message => message.type === 'library_restart');
        assert(restartIndex > 0, stdout);
        assert.equal(messages.filter(message => message.type === 'library_restart').length, 1);
        const restart = messages[restartIndex];
        assert(restart?.type === 'library_restart');
        assert.equal(restart.round, 1);
        assert.notEqual(restart.solverRunId, restart.previousSolverRunId);
        assert.equal(observed.observation.solverRunId, restart.solverRunId);
        assert.equal(
          messages.slice(0, restartIndex).findLast(message => message.type === 'observation')?.observation.solverRunId,
          restart.previousSolverRunId,
        );
        const observations = messages.flatMap(message => (message.type === 'observation' ? [message.observation] : []));
        assert(observations.every((observation, i) => i === 0 || observation.sequence > observations[i - 1]!.sequence));
        assert.deepEqual(JSON.parse(fs.readFileSync(path.join(journal, 'transitions.json'), 'utf8')), {
          webRunId: id,
          messages: [restart],
        });
        const checkedTurns = team ? 3 : 2;
        assert.equal(terminal.result.report.turns, checkedTurns);
        assert.equal(terminal.result.report.tokenBudget?.maxTotalTokens, 20);
        assert.equal(terminal.result.report.tokenBudget?.reportedTotalTokens, 4 * checkedTurns);
        assert.equal(terminal.result.report.libraryUsage?.installedModules, 3);
        assert.equal(terminal.result.report.libraryUsage?.installationRounds, 1);
        const active = JSON.parse(fs.readFileSync(path.join(work, 'active-run.json'), 'utf8'));
        const saved = JSON.parse(fs.readFileSync(active.output + '.runtime/state.json', 'utf8'));
        const frozen = saved.problem.frozenFiles;
        for (const module of [installed, dependency, requested]) {
          assert.equal(frozen[module.file], createHash('sha256').update(module.source).digest('hex'));
        }
        assert.match(saved.continuationDigest, /^[a-f0-9]{64}$/);
      }
    }
    assert.deepEqual(JSON.parse(fs.readFileSync(path.join(journal, 'terminal.json'), 'utf8')), {
      webRunId: id,
      messages: [terminal],
    });
    const saved = JSON.parse(fs.readFileSync(path.join(journal, 'observation.json'), 'utf8'));
    assert.equal(saved.webRunId, id);
    assert.equal(
      parseWorkerMessage(JSON.stringify(saved.messages[0]), { runId: id, sources: new Map() })?.type,
      'observation',
    );
  }
  assert(modelCalls > 0, 'The hosted gateway did not receive a native team request');
  assert.equal(httpsCalls, libraryOnly ? 0 : 1);
  console.log(
    libraryOnly
      ? 'Rust Web single-agent and team workers installed a requested catalog dependency, resumed, and passed independent Lean verification.'
      : 'Rust Web proof worker passed Lean, formalization handoff, team plan approval, public activity, observations, and disconnect recovery.',
  );
} finally {
  gateway.close();
  https?.close();
  fs.rmSync(root, { recursive: true, force: true });
}
