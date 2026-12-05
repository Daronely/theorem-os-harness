import fs from 'node:fs';
import { execFileSync } from 'node:child_process';
import * as processBackend from '../src/math/nativeProcess';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { projectMathematicsRuntimeEnvironment } from '../src/math/mathRuntimeEnvironment';
import type { MathematicsVerifierBatchRequest } from '../src/math/verifier';
import { LEAN_EVAL_BENCHMARK_COMMIT } from '../src/math/leanEvalCatalogAdapter';
import { readSolverRunState, writeSolverRunState } from '../src/solver/archive';
import { saveAgentTeamResearchArtifact } from '../src/solver/agentTeamResearch';
import { searchContinuation } from '../src/solver/continuationSearch';
import { seedSingleSolverContinuation } from '../src/solver/singleContinuationSeed';
import {
  freezeContinuationInput,
  MAX_CONTINUATION_ATTACHMENT_BYTES,
  readContinuationContents,
  readContinuationPage,
  type ContinuationManifest,
} from '../src/solver/continuationInput';
import { createDeclarationArtifactChecker, readDeclarationArtifacts } from '../src/solver/declarationArtifacts';
import { committedSource, commitSolverSources, git, readSolverProblem } from '../src/solver/problem';
import { taskVersion, type CooperativeTask } from '../src/solver/tasks';
import { withVerificationCheckpoints } from '../src/solver/verificationCheckpoint';
import { localExample, solverState } from './helpers/solver';
import { failedBatch, receiptBatch } from './helpers/verifier';
import { readMathAgentSkill } from '../src/runtime/codexSkills';
import { researchSkillIdentity } from '../src/solver/researchSkill';

const host = vi.hoisted(() => ({ verify: vi.fn(), build: vi.fn() }));
vi.mock('../src/math/mathBuildManifest', async original => ({
  ...(await original<typeof import('../src/math/mathBuildManifest')>()),
  readMathBuildManifestDigest: host.build,
}));
vi.mock('../src/math/verifier', async original => ({
  ...(await original<typeof import('../src/math/verifier')>()),
  checkManyFormalVerifications: host.verify,
  resolveMathematicsLakePackagesCache: () => undefined,
}));

const roots: string[] = [];
function fixture(keyword = 'lemma', localPackages = false, bare = false) {
  const f = localExample('single-continuation-test-');
  roots.push(f.directory);
  const oldDirectory = path.join(f.directory, 'old.runtime'),
    directory = path.join(f.directory, 'new.runtime');
  const dependency = path.join(f.directory, 'seed-package');
  if (localPackages) {
    fs.mkdirSync(dependency);
    fs.writeFileSync(path.join(dependency, 'FixtureDep.lean'), 'theorem seed_package_fact : True := True.intro\n');
    fs.writeFileSync(
      path.join(dependency, 'lakefile.toml'),
      'name = "fixturedep"\n[[lean_lib]]\nname = "FixtureDep"\n',
    );
    fs.copyFileSync(path.join(f.receipt.projectRoot, 'lean-toolchain'), path.join(dependency, 'lean-toolchain'));
    git(dependency, ['init', '--quiet']);
    git(dependency, ['add', '--', '.']);
    git(dependency, [
      '-c',
      'user.name=Fixture',
      '-c',
      'user.email=fixture@localhost',
      'commit',
      '--no-gpg-sign',
      '-qm',
      'Dependency',
    ]);
    const pin = git(dependency, ['rev-parse', 'HEAD']);
    const compile = path.join(process.env.HOME!, '.elan', 'toolchains', 'leanprover--lean4---v4.36.0', 'bin', 'lean');
    fs.mkdirSync(path.join(dependency, '.lake/build/lib/lean'), { recursive: true });
    execFileSync(compile, ['-o', '.lake/build/lib/lean/FixtureDep.olean', 'FixtureDep.lean'], { cwd: dependency });
    fs.appendFileSync(
      path.join(f.receipt.projectRoot, 'lakefile.toml'),
      '\n[[require]]\nname = "fixturedep"\ngit = "https://example.invalid/seed-package"\n',
    );
    const manifest = path.join(f.receipt.projectRoot, 'lake-manifest.json');
    const config = JSON.parse(fs.readFileSync(manifest, 'utf8'));
    config.packages = [
      {
        name: 'fixturedep',
        type: 'git',
        url: 'https://example.invalid/seed-package',
        rev: pin,
        inherited: false,
        configFile: 'lakefile.toml',
        manifestFile: 'lake-manifest.json',
      },
    ];
    fs.writeFileSync(manifest, JSON.stringify(config));
  }
  if (bare) {
    for (const file of ['lakefile.toml', 'lake-manifest.json']) fs.unlinkSync(path.join(f.receipt.projectRoot, file));
  }
  if (localPackages || bare) {
    for (const file of ['Submission.lean', 'Challenge.lean']) {
      const target = path.join(f.receipt.projectRoot, file);
      fs.writeFileSync(
        target,
        (localPackages ? 'import FixtureDep\n' : '') +
          'namespace Tutorial\nend Tutorial\n' +
          fs.readFileSync(target, 'utf8').replaceAll('Tutorial', 'Submission'),
      );
    }
    git(f.workspace, ['add', '--', 'generated']);
    git(f.workspace, [
      '-c',
      'user.name=Fixture',
      '-c',
      'user.email=fixture@localhost',
      'commit',
      '--no-gpg-sign',
      '-qm',
      'Freeze project fixture',
    ]);
    const receipt = {
      ...f.receipt,
      trustedFiles: f.receipt.trustedFiles.filter(file => fs.existsSync(path.join(f.receipt.projectRoot, file))),
      schema: 'deepscientist.mathematics.lean-eval-bootstrap-receipt.v1',
      receiptId: 'offline-seed',
      problemId: f.receipt.contract.problemId,
      benchmarkCommit: LEAN_EVAL_BENCHMARK_COMMIT,
      catalogHash: 'a'.repeat(64),
      leaderboardSource: 'disabled',
      createdAt: 1,
    };
    fs.writeFileSync(f.receipt.activeProblemPath, JSON.stringify(receipt));
    f.problem = readSolverProblem(f.workspace, f.receipt.activeProblemPath);
  }
  for (const runtimeDirectory of [oldDirectory, directory]) {
    fs.mkdirSync(runtimeDirectory, { mode: 0o700 });
    git(f.workspace, [
      'worktree',
      'add',
      '--quiet',
      '--detach',
      path.join(runtimeDirectory, 'worktree'),
      f.problem.baseCommit,
    ]);
  }
  const sourceWorktree = path.join(oldDirectory, 'worktree'),
    worktree = path.join(directory, 'worktree');
  if (localPackages) {
    fs.cpSync(dependency, path.join(worktree, f.problem.projectRelative, '.lake/packages/fixturedep'), {
      recursive: true,
    });
  }
  const peer = path.join(oldDirectory, 'worktree-2');
  git(f.workspace, ['worktree', 'add', '--quiet', '--detach', peer, f.problem.baseCommit]);
  const file = path.join(sourceWorktree, f.problem.projectRelative, 'Submission.lean');
  const sources = fs
    .readFileSync(file, 'utf8')
    .replace(
      'namespace Tutorial',
      `namespace Tutorial\n${keyword} saved_helper : True := ${localPackages ? 'seed_package_fact' : 'by trivial'}\n`,
    );
  fs.writeFileSync(file, sources);
  const canonicalNotes = '\ufeffcanonical λ notes\r\n';
  fs.writeFileSync(path.join(sourceWorktree, 'RESEARCH.md'), canonicalNotes);
  const canonical = commitSolverSources(f.problem, sourceWorktree);
  fs.writeFileSync(path.join(peer, 'RESEARCH.md'), '\ufeffunfinished peer λ notes\r\n');
  const draft = fs.readFileSync(path.join(peer, f.problem.projectRelative, 'Submission.lean'), 'utf8');
  fs.writeFileSync(
    path.join(peer, f.problem.projectRelative, 'Submission.lean'),
    draft.replace('namespace Tutorial', 'namespace Tutorial\nlemma worker_draft : True := by sorry\n'),
  );
  const helper: CooperativeTask = {
    id: 'saved',
    kind: 'lemma',
    proofPath: 'Submission.lean',
    theoremName: 'Tutorial.saved_helper',
    type: 'True',
    objective: 'Historical helper',
    revision: 0,
    dependsOn: [],
    ownerId: 'engineer',
  };
  const archived = solverState(f.problem, sourceWorktree, {
    runId: 'old-run',
    phase: 'running',
    taskDigest: mathDigest('Original task'),
    environmentDigest: mathDigest('old-environment'),
    turns: 12,
    usage: { totalTokens: 18000 },
    workerCount: 2,
    coordination: 'cooperative',
    workers: [
      { id: 'solver', role: 'lead', worktree: sourceWorktree, turns: 7, phase: 'running', threadId: 'old-lead' },
      { id: 'engineer', role: 'engineer', worktree: peer, turns: 5, phase: 'running', threadId: 'old-engineer' },
    ],
    cooperation: {
      canonicalCommit: canonical,
      tasks: [
        {
          task: helper,
          attempts: 1,
          status: 'integrated',
          integratedCheck: {
            commit: canonical,
            sourceDigest: mathDigest(sources),
            taskDigest: taskVersion(helper),
            seedCommit: f.problem.baseCommit,
            changes: [],
            passed: true,
            verification: { status: 'kernel_verified', results: [{ receiptId: 'old-receipt' }] } as never,
          },
        },
      ],
    },
  });
  const sourceStateFile = path.join(oldDirectory, 'state.json'),
    stateFile = path.join(directory, 'state.json');
  writeSolverRunState(sourceStateFile, archived);
  const buildFile = path.join(f.directory, 'build.json');
  fs.writeFileSync(buildFile, '{}');
  const state = solverState(f.problem, worktree, {
    runId: 'new-run',
    phase: 'prepared',
    taskDigest: archived.taskDigest,
    environmentDigest: mathDigest('new-environment'),
    buildDigest: mathDigest('{}'),
    methodDigest: mathDigest('new-method'),
    workerCount: 1,
    coordination: 'independent',
    researchMode: 'skill',
    researchSkill: { name: 'theoremos-research', digest: mathDigest('skill'), loading: 'native' },
  });
  writeSolverRunState(stateFile, state);
  const environmentFile = path.join(directory, 'environment-solver.json');
  const environment = projectMathematicsRuntimeEnvironment({ PATH: process.env.PATH });
  fs.writeFileSync(environmentFile, canonicalMathJson(environment), { mode: 0o400 });
  // This models the separately frozen skill projection owned by run.ts, outside the Lean source set.
  const skill = path.join(worktree, '.agents', 'skills', 'theoremos-research', 'SKILL.md');
  const skillText =
    '---\nname: theoremos-research\ndescription: Research the fixed mathematical problem with independent proof checks.\n---\nRetain exact research artifacts.\n';
  fs.mkdirSync(path.dirname(skill), { recursive: true });
  fs.writeFileSync(skill, skillText);
  state.researchSkill = researchSkillIdentity(readMathAgentSkill(skill, 'native'));
  writeSolverRunState(stateFile, state);
  const options = {
    sourceRun: sourceStateFile,
    run: stateFile,
    root: f.directory,
    buildManifest: buildFile,
    signal: new AbortController().signal,
    preparedEnvironment: environment,
  };
  return {
    ...f,
    directory,
    oldDirectory,
    sourceWorktree,
    worktree,
    sourceStateFile,
    stateFile,
    helper,
    archived,
    state,
    sources,
    canonical,
    canonicalNotes,
    peer,
    skill,
    skillText,
    options,
    seed: () => seedSingleSolverContinuation(options),
  };
}

beforeEach(() => {
  host.build.mockReset().mockImplementation((file: string) => mathDigest(fs.readFileSync(file)));
  host.verify
    .mockReset()
    .mockImplementation((request: MathematicsVerifierBatchRequest) =>
      receiptBatch(request, { sessionId: 'new-check', receiptId: (_index, name) => `fresh-${name}` }),
    );
});
afterEach(() => {
  vi.restoreAllMocks();
  for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

function addHistoricalHelper(f: ReturnType<typeof fixture>, name: string, type = 'True') {
  const file = path.join(f.sourceWorktree, f.problem.projectRelative, 'Submission.lean');
  const source = f.sources.replace(
    /(lemma|theorem) saved_helper/u,
    (_, keyword) => `${keyword} ${name} : True := by trivial\n${keyword} saved_helper`,
  );
  fs.writeFileSync(file, source);
  const commit = commitSolverSources(f.problem, f.sourceWorktree);
  const cooperation = f.archived.cooperation!;
  cooperation.canonicalCommit = commit;
  const helper = { ...f.helper, id: name, theoremName: `Tutorial.${name}`, type };
  cooperation.tasks.unshift({
    ...cooperation.tasks[0]!,
    task: helper,
    integratedCheck: { ...cooperation.tasks[0]!.integratedCheck!, commit, taskDigest: taskVersion(helper) },
  });
  writeSolverRunState(f.sourceStateFile, f.archived);
  return source;
}

describe('single researcher continuation', () => {
  it.runIf(process.env.THEOREMOS_TEST_PROCESS_ADDON)('captures the same frozen source as the legacy host', async () => {
    const f = fixture();
    const captured = processBackend.nativeProcess!.captureSeedSource(f.sourceStateFile, f.stateFile, f.state);
    vi.spyOn(processBackend, 'nativeProcess', 'get').mockReturnValue(undefined);
    await f.seed();
    const legacy = JSON.parse(fs.readFileSync(path.join(f.directory, 'continuation-single-source.json'), 'utf8'));
    legacy.source.capturedAt = expect.any(Number);
    expect(captured).toEqual(legacy);
  });

  it('imports canonical bytes, records drafts and costs, and independently checks helpers without restoring a task graph', async () => {
    const f = fixture(),
      oldState = fs.readFileSync(f.sourceStateFile),
      oldNotes = fs.readFileSync(path.join(f.peer, 'RESEARCH.md'));
    const report = await f.seed(),
      state = readSolverRunState(f.stateFile);
    expect(report).toMatchObject({
      stage: 'complete',
      checked: ['saved'],
      failed: [],
      evidence: 'fresh-helper-receipts',
    });
    expect(state).toMatchObject({ phase: 'prepared', turns: 0, runId: 'new-run', researchMode: 'skill' });
    for (const key of ['threadId', 'previousThreadIds', 'usage', 'workers', 'cooperation', 'check'])
      expect(state[key]).toBeUndefined();
    expect(fs.readFileSync(path.join(f.worktree, f.problem.projectRelative, 'Submission.lean'), 'utf8')).toBe(
      f.sources,
    );
    expect(fs.readFileSync(path.join(f.worktree, 'RESEARCH.md'), 'utf8')).toBe(f.canonicalNotes);
    expect(fs.readFileSync(f.skill, 'utf8')).toBe(f.skillText);
    const snapshot = path.join(f.directory, 'continuation.json');
    const history = JSON.parse(readContinuationPage(snapshot, state.continuationDigest!, 'seed-history').text);
    expect(history).toMatchObject({ runId: 'old-run', usage: { totalTokens: 18000 }, turns: 12 });
    const draft = JSON.parse(readContinuationPage(snapshot, state.continuationDigest!, 'draft-engineer').text);
    expect(draft.notes).toBe(oldNotes.toString('utf8'));
    expect(draft.sources['Submission.lean']).toContain('worker_draft');
    const artifacts = readDeclarationArtifacts(f.directory, state);
    expect(artifacts).toHaveLength(1);
    expect(artifacts[0].runId).toBe('new-run');
    expect(artifacts[0].proof.verification.results[0].receiptId).toBe('fresh-Tutorial.saved_helper');
    expect(host.verify).toHaveBeenCalledOnce();
    expect(fs.readFileSync(f.sourceStateFile)).toEqual(oldState);
    expect(fs.readFileSync(path.join(f.peer, 'RESEARCH.md'))).toEqual(oldNotes);
  });

  it
    .runIf(process.env.THEOREMOS_TEST_SEED_LEAN && process.env.THEOREMOS_TEST_CLI)
    .each(['empty', 'bare', 'local', 'trusted', 'packed', 'linked'])(
    'imports historical helpers in the standalone Rust CLI (package layout: %s)',
    packageLayout => {
      const hasPackages = packageLayout !== 'empty' && packageLayout !== 'bare';
      const f = fixture('theorem', hasPackages, packageLayout === 'bare');
      addHistoricalHelper(f, 'wrong_type', 'False');
      const cli = process.env.THEOREMOS_TEST_CLI!;
      const env = { ...process.env, PATH: '/usr/bin:/bin', THEOREMOS_BUN: '/missing/bun' };
      const build = JSON.parse(
        execFileSync(cli, ['build', '--native-only', '--state-root', path.join(f.directory, 'build-state')], {
          env,
          encoding: 'utf8',
        }),
      );
      const manifest = build.buildManifestRef;
      f.state.buildDigest = mathDigest(fs.readFileSync(manifest));
      writeSolverRunState(f.stateFile, f.state);
      const args = [
        'continuation-seed',
        '--source-run',
        f.sourceStateFile,
        '--run',
        f.stateFile,
        '--build-manifest',
        manifest,
      ];
      const archive = fs.readFileSync(f.sourceStateFile);
      const localCache = path.join(f.worktree, f.problem.projectRelative, '.lake/packages');
      if (hasPackages) {
        const pkg = path.join(localCache, 'fixturedep');
        if (packageLayout === 'linked') {
          const main = path.join(f.directory, 'package-main');
          fs.renameSync(pkg, main);
          git(main, ['worktree', 'add', '--quiet', '-b', 'fixture-linked', pkg, 'HEAD']);
          fs.cpSync(path.join(main, '.lake'), path.join(pkg, '.lake'), { recursive: true });
          expect(fs.statSync(path.join(pkg, '.git')).isFile()).toBe(true);
        }
        const pinned = git(pkg, ['rev-parse', 'HEAD']);
        git(pkg, [
          '-c',
          'user.name=Fixture',
          '-c',
          'user.email=fixture@localhost',
          'commit',
          '--allow-empty',
          '--no-gpg-sign',
          '-qm',
          'Alternate revision',
        ]);
        if (packageLayout === 'packed') git(pkg, ['pack-refs', '--all', '--prune']);
        expect(() => execFileSync(cli, args, { env, stdio: 'pipe' })).toThrow(/math_lake_packages_unavailable/u);
        expect(fs.existsSync(path.join(f.directory, 'continuation-single-source.json'))).toBe(false);
        git(pkg, ['update-ref', 'HEAD', pinned]);
        if (packageLayout === 'packed') {
          git(pkg, ['pack-refs', '--all', '--prune']);
          expect(fs.existsSync(path.join(pkg, '.git', git(pkg, ['symbolic-ref', 'HEAD'])))).toBe(false);
        }
      }
      const envFile = path.join(f.directory, 'environment-solver.json');
      const trustedCache = path.join(f.directory, 'trusted-cache');
      if (packageLayout === 'trusted') {
        fs.renameSync(localCache, trustedCache);
        expect(() => execFileSync(cli, args, { env, stdio: 'pipe' })).toThrow(/math_lake_packages_unavailable/u);
        expect(fs.existsSync(path.join(f.directory, 'continuation-single-source.json'))).toBe(false);
      }
      fs.chmodSync(envFile, 0o600);
      fs.writeFileSync(
        envFile,
        canonicalMathJson(
          projectMathematicsRuntimeEnvironment({
            PATH: '/usr/bin:/bin',
            ELAN_HOME: path.join(process.env.HOME!, '.elan'),
            DEEPSCIENTIST_MATH_ENV_FILE: envFile,
            DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT: '{"fixture":"expired-holder"}',
            DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS: packageLayout === 'trusted' ? trustedCache : '',
          }),
        ),
      );
      if (packageLayout !== 'trusted') {
        expect(() => execFileSync(cli, args, { env, stdio: 'pipe' })).toThrow(
          /math_continuation_seed_environment_not_frozen/u,
        );
        expect(JSON.parse(fs.readFileSync(path.join(f.directory, 'continuation-seed.json'), 'utf8')).stage).toBe(
          'interrupted',
        );
      }
      fs.chmodSync(envFile, 0o400);
      const run = JSON.parse(execFileSync(cli, args, { env, encoding: 'utf8' }).trim().split('\n').at(-1)!);
      expect(run, JSON.stringify(run.declarationFailures)).toMatchObject({
        stage: 'complete',
        checked: ['saved'],
        failed: ['wrong_type'],
      });
      const artifacts = readDeclarationArtifacts(f.directory, readSolverRunState(f.stateFile));
      expect(artifacts).toHaveLength(1);
      const [proof] = artifacts;
      expect(proof.proof.commit).toBe(run.canonicalCommit);
      expect(proof.proof.verification.targetCommit).not.toBe(run.canonicalCommit);
      expect(proof.proof.verification.results[0]).toMatchObject({
        theoremName: 'Tutorial.saved_helper',
        toolchain: packageLayout === 'bare' ? { lean: 'lean' } : { lean: 'lake', lake: 'lakefile.toml' },
        sourceDeclarationHash: proof.declarationHash,
        statementHash: proof.declarationDigest,
        status: 'kernel_verified',
      });
      expect(fs.readFileSync(f.sourceStateFile)).toEqual(archive);
    },
    120_000,
  );

  it.runIf(process.env.THEOREMOS_TEST_SEED_LEAN)(
    'rechecks a valid helper and a wrong type with real Lean',
    async () => {
      const f = fixture('theorem');
      addHistoricalHelper(f, 'wrong_type', 'False');
      const verifier = await vi.importActual<typeof import('../src/math/verifier')>('../src/math/verifier');
      host.verify.mockImplementation(verifier.checkManyFormalVerifications);
      const report = await f.seed();
      expect(report, JSON.stringify(report.declarationFailures)).toMatchObject({
        stage: 'complete',
        checked: ['saved'],
        failed: ['wrong_type'],
      });
      const [artifact] = readDeclarationArtifacts(f.directory, readSolverRunState(f.stateFile));
      expect(artifact.proof.commit).toBe(report.canonicalCommit);
      expect(artifact.proof.verification.targetCommit).not.toBe(report.canonicalCommit);
      expect(artifact.proof.verification.results[0]).toMatchObject({
        status: 'kernel_verified',
        theoremName: 'Tutorial.saved_helper',
        sourceDeclarationHash: artifact.declarationHash,
        targetCommit: artifact.proof.verification.targetCommit,
        statementHash: artifact.declarationDigest,
      });
    },
    120_000,
  );

  it.runIf(process.env.THEOREMOS_TEST_SEED_LEAN && process.env.THEOREMOS_TEST_PROCESS_ADDON)(
    'interrupts publication if the frozen projection changes before its native check',
    async () => {
      const f = fixture('theorem');
      const backend = processBackend.nativeProcess!;
      const verifier = await vi.importActual<typeof import('../src/math/verifier')>('../src/math/verifier');
      host.verify.mockImplementation(verifier.checkManyFormalVerifications);
      const checked = vi.fn();
      class ChangedProjection {
        private readonly compiler = new backend.SeedDeclarationVerifier();
        cancel() {
          this.compiler.cancel();
        }
        run(...args: Parameters<InstanceType<typeof backend.SeedDeclarationVerifier>['run']>) {
          checked();
          fs.appendFileSync(path.join(args[0], 'Submission.lean'), '\n-- source changed\n');
          return this.compiler.run(...args);
        }
      }
      vi.spyOn(processBackend, 'nativeProcess', 'get').mockReturnValue({
        ...backend,
        SeedDeclarationVerifier: ChangedProjection,
      });
      await expect(f.seed()).rejects.toThrow('math_declaration_artifact_source_changed');
      expect(checked).toHaveBeenCalledOnce();
      expect(readDeclarationArtifacts(f.directory, readSolverRunState(f.stateFile))).toHaveLength(0);
    },
    120_000,
  );

  it('checks two historical helpers in one session and publishes independent receipts', async () => {
    const f = fixture();
    addHistoricalHelper(f, 'other_helper');
    expect(await f.seed()).toMatchObject({ stage: 'complete', checked: ['other_helper', 'saved'], failed: [] });
    expect(host.verify).toHaveBeenCalledOnce();
    expect(host.verify.mock.calls[0]![1].expectedDeclarationTypes).toEqual({
      'Tutorial.other_helper': 'True',
      'Tutorial.saved_helper': 'True',
    });
    const artifacts = readDeclarationArtifacts(f.directory, readSolverRunState(f.stateFile));
    expect(artifacts.map(item => item.proof.verification.results.map(receipt => receipt.receiptId))).toEqual([
      ['fresh-Tutorial.other_helper'],
      ['fresh-Tutorial.saved_helper'],
    ]);
  });

  it('keeps a rejected helper advisory and checks the next helper against the same frozen source', async () => {
    const f = fixture();
    const source = addHistoricalHelper(f, 'rejected_helper', 'False');
    const typeRejection = (request: MathematicsVerifierBatchRequest) =>
      failedBatch(receiptBatch(request, { sessionId: 'failed-check', receiptId: index => `failed-${index}` }), {
        stdoutPreview: () => 'Query.lean:5:1: error: Helper declaration has a different type',
      });
    host.verify.mockImplementationOnce(typeRejection).mockImplementationOnce(typeRejection);
    const report = await f.seed();
    expect(report).toMatchObject({
      stage: 'complete',
      checked: ['saved'],
      failed: ['rejected_helper'],
      evidence: 'fresh-helper-receipts',
      declarationFailures: [
        { id: 'rejected_helper', name: 'Tutorial.rejected_helper', error: expect.stringContaining('different type') },
      ],
    });
    const artifacts = readDeclarationArtifacts(f.directory, readSolverRunState(f.stateFile));
    expect(artifacts.map(item => item.proof.verification.results[0].receiptId)).toEqual([
      'fresh-Tutorial.saved_helper',
    ]);
    expect(host.verify.mock.calls.map(([request]) => request.items.map(item => item.theoremName))).toEqual([
      ['Tutorial.rejected_helper', 'Tutorial.saved_helper'],
      ['Tutorial.rejected_helper'],
      ['Tutorial.saved_helper'],
    ]);
    expect(fs.readFileSync(path.join(f.worktree, f.problem.projectRelative, 'Submission.lean'), 'utf8')).toBe(source);
  });

  it('retries helpers one at a time when their shared batch exceeds the verification deadline', async () => {
    const f = fixture();
    addHistoricalHelper(f, 'other_helper');
    host.verify.mockImplementationOnce((request: MathematicsVerifierBatchRequest) => {
      const batch = receiptBatch(request, { sessionId: 'slow-check', receiptId: index => `slow-${index}` });
      return {
        ...batch,
        status: 'blocked',
        results: batch.results.map(result => ({
          ...result,
          status: 'blocked',
          error: 'Formal verification batch deadline exceeded.',
        })),
      };
    });
    expect(await f.seed()).toMatchObject({ stage: 'complete', checked: ['other_helper', 'saved'], failed: [] });
    expect(host.verify.mock.calls.map(([request]) => request.items.map(item => item.theoremName))).toEqual([
      ['Tutorial.other_helper', 'Tutorial.saved_helper'],
      ['Tutorial.other_helper'],
      ['Tutorial.saved_helper'],
    ]);
  });

  it('retries helpers one at a time when their shared batch reaches a verification checkpoint', async () => {
    const f = fixture();
    addHistoricalHelper(f, 'other_helper');
    host.verify.mockImplementationOnce((request: MathematicsVerifierBatchRequest) => {
      const batch = receiptBatch(request, { sessionId: 'slow-check', receiptId: index => `slow-${index}` });
      return {
        ...batch,
        status: 'blocked',
        results: batch.results.map(result => ({ ...result, status: 'blocked', error: 'Lean verification timed out.' })),
      };
    });
    const events: string[] = [];
    const report = await withVerificationCheckpoints(
      {
        environmentDigest: mathDigest('env'),
        problemReceiptDigest: mathDigest('problem'),
        checkpoints: [],
        save: () => {},
        emit: event => {
          events.push(event);
        },
      },
      () => seedSingleSolverContinuation({ ...f.options, timeoutMs: 60_000 }),
    );
    expect(report).toMatchObject({ stage: 'complete', checked: ['other_helper', 'saved'], failed: [] });
    expect(events.filter(event => event === 'verification_checkpoint')).toHaveLength(1);
    expect(host.verify).toHaveBeenCalledTimes(3);
  });

  it('records each helper failure when an operational batch failure repeats in isolation', async () => {
    const f = fixture();
    addHistoricalHelper(f, 'other_helper');
    host.verify.mockImplementation((request: MathematicsVerifierBatchRequest) => {
      const batch = receiptBatch(request, { sessionId: 'down', receiptId: index => `down-${index}` });
      return {
        ...batch,
        status: 'blocked',
        results: batch.results.map(result => ({ ...result, status: 'blocked', error: 'Lean worker crashed.' })),
      };
    });
    expect(await f.seed()).toMatchObject({ stage: 'complete', checked: [], failed: ['other_helper', 'saved'] });
    expect(host.verify).toHaveBeenCalledTimes(3);
  });

  it('does not reinterpret a historical conditional helper as an unconditional candidate', async () => {
    const f = fixture();
    f.archived.cooperation!.tasks[0].integratedCheck!.conditions = [
      { taskId: 'condition', taskDigest: mathDigest('condition') },
    ];
    writeSolverRunState(f.sourceStateFile, f.archived);
    expect(await f.seed()).toMatchObject({ stage: 'complete', candidates: [], checked: [] });
    expect(host.verify).not.toHaveBeenCalled();
  });

  it('retries an interrupted zero-turn import from the frozen capture even if the old run has changed', async () => {
    const f = fixture();
    addHistoricalHelper(f, 'other_helper');
    f.state.pendingContinuationSource = f.sourceStateFile;
    writeSolverRunState(f.stateFile, f.state);
    const deferred = await seedSingleSolverContinuation({ ...f.options, deferChecks: true });
    expect(deferred).toMatchObject({
      stage: 'awaiting-checks',
      candidates: ['other_helper', 'saved'],
      checked: [],
      sourcesInstalled: true,
      evidence: 'advisory-sources-require-recheck',
    });
    expect(host.verify).not.toHaveBeenCalled();
    expect(readSolverRunState(f.stateFile)).toMatchObject({
      continuationDigest: deferred.snapshotDigest,
      pendingContinuationSource: f.sourceStateFile,
    });
    host.verify.mockRejectedValueOnce(new Error('fixture_interrupted_check'));
    await expect(f.seed()).rejects.toThrow('fixture_interrupted_check');
    expect(host.verify).toHaveBeenCalledOnce();
    expect(readSolverRunState(f.stateFile).pendingContinuationSource).toBe(f.sourceStateFile);
    const frozen = fs.readFileSync(path.join(f.directory, 'continuation-single-source.json'));
    fs.appendFileSync(path.join(f.sourceWorktree, 'RESEARCH.md'), 'New old-run activity after capture');
    f.archived.turns += 1;
    writeSolverRunState(f.sourceStateFile, f.archived);
    expect(await f.seed()).toMatchObject({ stage: 'complete', checked: ['other_helper', 'saved'] });
    expect(readSolverRunState(f.stateFile).pendingContinuationSource).toBeUndefined();
    expect(fs.readFileSync(path.join(f.directory, 'continuation-single-source.json'))).toEqual(frozen);
    expect(fs.readFileSync(path.join(f.worktree, 'RESEARCH.md'), 'utf8')).toBe(f.canonicalNotes);
  });

  it('stores shared declaration source bytes once and resumes a legacy oversized capture from its frozen bytes', async () => {
    const f = fixture();
    const key = 'Submission.lean',
      file = path.join(f.sourceWorktree, f.problem.projectRelative, key);
    const name = 'Tutorial.saved_helper',
      source = f.sources + '\n/- ' + 'archive-source\n'.repeat(75_000) + '-/\n';
    fs.writeFileSync(file, source);
    const commit = commitSolverSources(f.problem, f.sourceWorktree);
    f.archived.cooperation!.canonicalCommit = commit;
    writeSolverRunState(f.sourceStateFile, f.archived);
    const check = createDeclarationArtifactChecker({
      state: f.archived,
      worktree: f.sourceWorktree,
      commit,
      env: f.options.preparedEnvironment,
      signal: f.options.signal,
      assertWriterStopped: () => {},
    });
    const [first] = await check([{ file: key, name, type: 'True' }]);
    const { id: _id, ...receipt } = first!;
    const artifacts = Array.from({ length: 17 }, (_, i) => {
      const record = { ...receipt, declaration: { ...receipt.declaration, description: `Recorded note ${i}` } };
      return { ...record, id: mathDigest(canonicalMathJson(record)) };
    });
    const declarationFile = path.join(f.oldDirectory, 'declarations.json');
    fs.writeFileSync(
      declarationFile,
      canonicalMathJson({
        schema: 'theorem-os.declaration-artifacts.v1',
        runId: f.archived.runId,
        problemReceiptDigest: f.problem.receiptDigest,
        environmentDigest: f.archived.environmentDigest,
        artifacts,
      }),
    );
    const frozenFile = path.join(f.directory, 'continuation-single-source.json');
    const snapshotFile = path.join(f.directory, 'continuation.json'),
      archiveId = 'seed-declaration-artifacts';
    const fresh = await f.seed();
    expect(fresh).toMatchObject({ stage: 'complete', checked: ['saved'] });
    const frozen = JSON.parse(fs.readFileSync(frozenFile, 'utf8'));
    const archive = frozen.documents.find((item: { id: string }) => item.id === archiveId)!;
    expect(JSON.parse(archive.text)).toEqual({
      schema: 'theorem-os.continuation-declaration-archive.v2',
      artifacts,
      sourcesByCommit: { [commit]: { [key]: source } },
    });
    const firstSnapshot = readContinuationContents(snapshotFile, fresh.snapshotDigest!);
    expect(
      firstSnapshot.contents.get(
        firstSnapshot.snapshot.manifest.attachments.find(item => item.id === archiveId)!.sha256,
      ),
    ).toBe(archive.text);

    // Recreate a legacy failure after the source capture was written and before any destination install.
    git(f.worktree, ['reset', '--hard', f.problem.baseCommit]);
    writeSolverRunState(f.stateFile, f.state);
    for (const entry of ['continuation.json', 'continuation-seed.json', 'declarations.json'])
      fs.unlinkSync(path.join(f.directory, entry));
    archive.text = canonicalMathJson(artifacts.map(artifact => ({ artifact, sources: { [key]: source } })));
    expect(Buffer.byteLength(archive.text)).toBeGreaterThan(MAX_CONTINUATION_ATTACHMENT_BYTES);
    const legacy = canonicalMathJson(frozen),
      sourceDigest = mathDigest(legacy);
    fs.unlinkSync(frozenFile);
    fs.writeFileSync(frozenFile, legacy, { mode: 0o400 });
    fs.unlinkSync(declarationFile);
    fs.writeFileSync(file, '-- the source has changed since capture\n');
    host.verify.mockClear();
    const retried = await f.seed();
    expect(retried).toMatchObject({ stage: 'complete', sourceDigest, checked: ['saved'] });
    expect(host.verify).toHaveBeenCalledOnce();
    expect(mathDigest(fs.readFileSync(frozenFile))).toBe(sourceDigest);
    expect(fs.readFileSync(path.join(f.worktree, f.problem.projectRelative, key), 'utf8')).toBe(source);
    const index = JSON.parse(readContinuationPage(snapshotFile, retried.snapshotDigest!, archiveId).text);
    expect(index).toEqual({
      schema: 'theorem-os.continuation-declaration-archive-index.v1',
      capture: { runId: f.state.runId, file: 'continuation-single-source.json', sha256: sourceDigest },
      declarations: artifacts.map(({ id }) => ({ id, name, file: key, commit })),
    });
    const repeated = await f.seed();
    expect(repeated).toMatchObject({ snapshotDigest: retried.snapshotDigest, sourceDigest, checked: ['saved'] });
  }, 30_000);

  it('rejects changed destination source and started research instead of overwriting it', async () => {
    const f = fixture();
    await f.seed();
    const target = path.join(f.worktree, f.problem.projectRelative, 'Submission.lean');
    fs.appendFileSync(target, '\n-- new work\n');
    await expect(f.seed()).rejects.toThrow('math_continuation_seed_destination_changed');
    expect(fs.readFileSync(target, 'utf8')).toContain('-- new work');
    git(f.worktree, ['checkout', '--', path.relative(f.worktree, target)]);
    const state = readSolverRunState(f.stateFile);
    state.turns = 1;
    state.threadId = 'new-thread';
    writeSolverRunState(f.stateFile, state);
    await expect(f.seed()).rejects.toThrow('math_continuation_seed_requires_fresh_prepared_run');
  });

  it('binds a frozen import to the destination skill and environment identities', async () => {
    const f = fixture();
    host.verify.mockRejectedValueOnce(new Error('interrupted'));
    await expect(f.seed()).rejects.toThrow('interrupted');
    const state = readSolverRunState(f.stateFile);
    state.researchSkill!.digest = mathDigest('different-skill');
    writeSolverRunState(f.stateFile, state);
    await expect(f.seed()).rejects.toThrow('math_research_skill_changed');
  });

  it('re-pins an existing untracked skill projection for each freshly loaded problem on retry', async () => {
    const f = fixture();
    expect(git(f.worktree, ['ls-files', '--others', '--exclude-standard', '--', '.agents'])).toContain('SKILL.md');
    host.verify.mockRejectedValueOnce(new Error('interrupted'));
    await expect(f.seed()).rejects.toThrow('interrupted');
    expect(await f.seed()).toMatchObject({ stage: 'complete', checked: ['saved'] });
    expect(fs.readFileSync(f.skill, 'utf8')).toBe(f.skillText);
    expect(git(f.worktree, ['ls-files', '--', '.agents'])).toBe('');
  });

  it('does not overwrite new untracked research notes during an interrupted retry', async () => {
    const f = fixture();
    // Freeze an import, then model the crash before its first destination install.
    host.verify.mockRejectedValueOnce(new Error('interrupted'));
    await expect(f.seed()).rejects.toThrow('interrupted');
    git(f.worktree, ['reset', '--hard', f.problem.baseCommit]);
    const notesFile = path.join(f.worktree, 'RESEARCH.md');
    fs.writeFileSync(notesFile, 'New destination research');
    await expect(f.seed()).rejects.toThrow('math_continuation_seed_destination_changed');
    expect(fs.readFileSync(notesFile, 'utf8')).toBe('New destination research');
  });

  it('can continue a single source without inventing cooperative task state', async () => {
    const f = fixture();
    delete f.archived.cooperation;
    delete f.archived.workers;
    f.archived.workerCount = 1;
    f.archived.coordination = 'independent';
    f.archived.threadId = 'old-single-thread';
    writeSolverRunState(f.sourceStateFile, f.archived);
    expect(await f.seed()).toMatchObject({ stage: 'complete', candidates: [] });
    const state = readSolverRunState(f.stateFile),
      contents = readContinuationContents(path.join(f.directory, 'continuation.json'), state.continuationDigest!);
    expect(contents.snapshot.manifest.attachments.map(item => item.id)).toContain('draft-solver');
    expect(state.threadId).toBeUndefined();
    expect(state.cooperation).toBeUndefined();
    expect(host.verify).not.toHaveBeenCalled();
    expect(
      committedSource(
        f.worktree,
        git(f.worktree, ['rev-parse', 'HEAD']),
        `${f.problem.projectRelative}/Submission.lean`,
      ),
    ).toBe(f.sources);
  });

  it('carries checked archive bytes of explicit member notes as searchable advisory history, without importing private summaries', async () => {
    const f = fixture(),
      text = 'A counterexample at the endpoint disproves the proposed monotonicity inference.\r\n';
    delete f.archived.workers;
    delete f.archived.cooperation;
    f.archived.coordination = 'independent';
    f.archived.workerCount = 1;
    const directory = path.join(f.oldDirectory, 'agent-team/research'),
      privateSummary = 'private-terminal-response';
    const save = (taskId: string, commit: string) =>
      saveAgentTeamResearchArtifact({
        state: f.archived,
        directory,
        worktree: f.peer,
        agentId: 'researcher',
        taskId,
        commit,
        summary: privateSummary,
        status: 'interrupted',
      });
    const missing = save('no-notes', f.problem.baseCommit);
    fs.writeFileSync(path.join(f.peer, 'RESEARCH.md'), text);
    const commit = commitSolverSources(f.problem, f.peer),
      first = save('endpoint', commit),
      second = save('boundary', commit);
    fs.writeFileSync(path.join(f.peer, 'RESEARCH.md'), 'new unpublished draft');
    f.archived.agentTeam = {
      schema: 'theorem-os.agent-team.v1',
      transport: 'native-agent-control',
      workers: [],
      deliveries: [],
      adoptions: [],
      events: [],
      operations: [],
      researchArtifacts: [first, first, second, missing],
    };
    writeSolverRunState(f.sourceStateFile, f.archived);
    const migrated = await f.seed(),
      state = readSolverRunState(f.stateFile),
      file = path.join(f.directory, 'continuation.json');
    const input = readContinuationContents(file, migrated.snapshotDigest!);
    const refs = input.snapshot.manifest.attachments.filter(item => item.id.startsWith('member-notes-'));
    expect(refs).toHaveLength(1);
    expect(refs[0]!.provenance).toMatchObject({
      runId: f.archived.runId,
      source: f.sourceStateFile,
      commit,
      evidence: 'recorded-not-replayed',
    });
    const note = input.contents.get(refs[0]!.sha256)!;
    expect(note.slice(note.indexOf('\n') + 1)).toBe(text);
    expect(JSON.parse(note.split('\n')[0]!)).toMatchObject({
      advisory: true,
      originalProblemAcceptance: 'not-assessed',
      sha256: mathDigest(text),
      origins: [
        expect.objectContaining({ artifactId: first.id, agentId: 'researcher', taskId: 'endpoint' }),
        expect.objectContaining({ artifactId: second.id, taskId: 'boundary' }),
      ],
    });
    expect(
      JSON.stringify(searchContinuation(file, migrated.snapshotDigest!, 'monotonicity', { kinds: ['research-notes'] })),
    ).toContain(refs[0]!.id);
    const captured = fs.readFileSync(path.join(f.directory, 'continuation-single-source.json'), 'utf8');
    for (const secret of [privateSummary, 'new unpublished draft']) expect(captured).not.toContain(secret);
    expect(migrated.candidates).toEqual([]);
    expect(migrated.checked).toEqual([]);
    expect(host.verify).not.toHaveBeenCalled();
    expect(state.agentTeam).toBeUndefined();
    expect(state.check).toBeUndefined();

    const laterDir = path.join(f.oldDirectory, '..', 'third.runtime'),
      laterTree = path.join(laterDir, 'worktree');
    fs.mkdirSync(laterDir, { mode: 0o700 });
    git(f.workspace, ['worktree', 'add', '--quiet', '--detach', laterTree, f.problem.baseCommit]);
    const skillDir = path.dirname(path.join(laterTree, path.relative(f.worktree, f.skill)));
    fs.mkdirSync(skillDir, { recursive: true });
    fs.writeFileSync(path.join(skillDir, 'SKILL.md'), f.skillText);
    const laterStateFile = path.join(laterDir, 'state.json');
    writeSolverRunState(laterStateFile, { ...f.state, runId: 'third-run', worktree: laterTree });
    const later = await seedSingleSolverContinuation({ ...f.options, sourceRun: f.stateFile, run: laterStateFile });
    const repeated = readContinuationContents(path.join(laterDir, 'continuation.json'), later.snapshotDigest!);
    expect(repeated.snapshot.manifest.attachments.filter(item => item.sha256 === refs[0]!.sha256)).toEqual([
      expect.objectContaining({ kind: 'research-notes', provenance: refs[0]!.provenance }),
    ]);
  });

  it('preserves a full historical attachment set across repeated migration within existing manifest bounds', async () => {
    const f = fixture(),
      bodies = Array.from({ length: 32 }, (_, index) => `reference ${index}: λ\n\"exact\"\r\n`);
    const manifest: ContinuationManifest = {
      schema: 'theorem-os.continuation-snapshot.v1',
      taskDigest: f.archived.taskDigest,
      problemReceiptDigest: f.problem.receiptDigest,
      attachments: bodies.map((text, index) => ({
        id: `reference-${index}`,
        kind: 'reference',
        path: `ref-${index}.txt`,
        sha256: mathDigest(text),
        bytes: Buffer.byteLength(text),
        contentPath: `continuation/${mathDigest(text)}.txt`,
        provenance: { runId: 'earlier-run', evidence: 'unverified' },
      })),
    };
    const old = freezeContinuationInput(
      {
        manifest,
        digest: mathDigest(canonicalMathJson(manifest)),
        contents: new Map(bodies.map(text => [mathDigest(text), text])),
      },
      f.oldDirectory,
    );
    f.archived.continuationDigest = old.digest;
    writeSolverRunState(f.sourceStateFile, f.archived);
    const report = await f.seed(),
      state = readSolverRunState(f.stateFile);
    expect(report.stage).toBe('complete');
    const next = readContinuationContents(path.join(f.directory, 'continuation.json'), state.continuationDigest!);
    expect(next.snapshot.manifest.attachments.length).toBeLessThanOrEqual(32);
    const texts = [...next.contents.values()].join('\n');
    for (const text of bodies) expect(texts).toContain(text);
    expect(texts).toContain('earlier-run');
    expect(texts).toContain('textSha256');
  });

  it('rejects a member note reference outside the host archive before creating the frozen seed', async () => {
    const f = fixture();
    const ref = saveAgentTeamResearchArtifact({
      state: f.archived,
      directory: path.join(f.oldDirectory, 'alternate'),
      agentId: 'researcher',
      taskId: 'archived',
      worktree: f.sourceWorktree,
      commit: f.canonical,
      summary: 'Terminal response',
      status: 'completed',
    });
    f.archived.agentTeam = {
      schema: 'theorem-os.agent-team.v1',
      transport: 'native-agent-control',
      workers: [],
      deliveries: [],
      adoptions: [],
      events: [],
      operations: [],
      researchArtifacts: [ref],
    };
    writeSolverRunState(f.sourceStateFile, f.archived);
    await expect(f.seed()).rejects.toThrow('math_agent_team_research_reference_changed');
    expect(fs.existsSync(path.join(f.directory, 'continuation-single-source.json'))).toBe(false);
    expect(readSolverRunState(f.stateFile).continuationDigest).toBeUndefined();
  });

  it('projects private run history before freezing a new snapshot, including renamed and nested legacy diagnostics', async () => {
    const f = fixture();
    const privateCard = 'PRIVATE_CARD_BODY_CANARY',
      privateTurn = 'PRIVATE_WORKER_TURN_CANARY';
    f.archived.agentTeam = {
      schema: 'theorem-os.agent-team.v1',
      workers: [],
      adoptions: [],
      events: [],
      deliveries: [],
      operations: [{ key: 'example-call', digest: 'a'.repeat(64), result: { response: privateTurn } }],
    };
    f.archived.usage = { totalTokens: 480, customBackendField: privateCard };
    const legacy = JSON.stringify(
      { ...f.archived, runId: 'prior-generation', historicalPrivateConfiguration: privateCard },
      null,
      2,
    );
    const provenance = {
      runId: 'prior-generation',
      source: '/archived/source/state.json',
      evidence: 'recorded-not-replayed' as const,
    };
    const framed = (id: string, body: string) =>
      canonicalMathJson({
        schema: 'theorem-os.continuation-text-record.v1',
        id,
        kind: 'diagnostics',
        provenance,
        textLength: body.length,
        textBytes: Buffer.byteLength(body),
        textSha256: mathDigest(body),
      }) +
      '\n' +
      body +
      '\n';
    const note = 'Exact mathematical study note 🧮\nincluding empty lines\n\n';
    const bodies = [legacy, framed('previous-7', framed('previous-11', legacy) + framed('probe', note)), note];
    const manifest: ContinuationManifest = {
      schema: 'theorem-os.continuation-snapshot.v1',
      taskDigest: f.archived.taskDigest,
      problemReceiptDigest: f.problem.receiptDigest,
      attachments: bodies.map((body, i) => ({
        id: 'previous-' + (i + 1),
        kind: i === 2 ? 'research-notes' : 'diagnostics',
        path: i + '.txt',
        bytes: Buffer.byteLength(body),
        sha256: mathDigest(body),
        contentPath: 'continuation/' + mathDigest(body) + '.txt',
        provenance,
      })),
    };
    const source = freezeContinuationInput(
      {
        manifest,
        digest: mathDigest(canonicalMathJson(manifest)),
        contents: new Map(bodies.map(body => [mathDigest(body), body])),
      },
      f.oldDirectory,
    );
    f.archived.continuationDigest = source.digest;
    writeSolverRunState(f.sourceStateFile, f.archived);
    const sourceBytes = fs.readFileSync(f.sourceStateFile);
    const result = await f.seed(),
      next = readContinuationContents(path.join(f.directory, 'continuation.json'), result.snapshotDigest!);
    const read = (id: string) =>
      next.contents.get(next.snapshot.manifest.attachments.find(item => item.id === id)!.sha256)!;
    expect(JSON.parse(read('seed-history'))).toMatchObject({
      schema: 'theorem-os.single-continuation-history.v1',
      stateDigest: mathDigest(sourceBytes),
      usage: { totalTokens: 480 },
    });
    expect(JSON.parse(read('previous-1'))).toMatchObject({
      runId: 'prior-generation',
      stateDigest: mathDigest(legacy),
    });
    expect(read('previous-2')).toContain(mathDigest(legacy));
    expect(read('previous-2')).toContain(note);
    expect(read('previous-3')).toBe(note);
    expect(next.snapshot.manifest.attachments.find(item => item.id === 'previous-3')!.provenance).toEqual(provenance);
    const saved =
      fs.readFileSync(path.join(f.directory, 'continuation-single-source.json'), 'utf8') +
      [...next.contents.values()].join('');
    for (const privateValue of [privateCard, privateTurn, 'old-engineer']) expect(saved).not.toContain(privateValue);
    expect(fs.readFileSync(f.sourceStateFile)).toEqual(sourceBytes);
  });
});

vi.mock('../src/math/nativeProcess', async importOriginal => {
  const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON;
  if (!addon) return importOriginal();
  const handle = { exports: {} };
  process.dlopen(handle, addon);
  return {
    get nativeProcess() {
      return handle.exports;
    },
  };
});
