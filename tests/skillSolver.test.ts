import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { readMathAgentSkill } from '../src/runtime/codexSkills';
import { readSolverRunState, writeSolverRunState } from '../src/solver/archive';
import { directSolverModules } from '../src/solver/modules';
import { prepareResearchSkill, researchSkillIdentity } from '../src/solver/researchSkill';
import { runSolver } from '../src/solver/run';
import { assertSolverSources, git } from '../src/solver/problem';
import { localExample } from './helpers/solver';
import { bindResearchHarness } from '../src/runtime/researchHarness';
import { prepareWestlakeProfile } from '../src/runtime/westlake';
import * as connectivity from '../src/runtime/codexConnectivity';
import { ExecutionDeadline } from '../src/runtime/executionDeadline';

vi.mock('../src/math/mathBuildManifest', async original => ({
  ...(await original<typeof import('../src/math/mathBuildManifest')>()),
  readMathBuildManifest: vi.fn(),
  readMathBuildManifestDigest: (await import('./helpers/buildManifest')).fixtureBuildDigest,
}));
vi.mock('../src/math/leanToolchainReadiness', () => ({
  checkResolvedLeanToolchainReadiness: () => ({ status: 'ready' }),
}));
vi.mock('../src/math/leanDiagnostics', async original => ({
  ...(await original<typeof import('../src/math/leanDiagnostics')>()),
  runLeanDiagnostics: async () => ({ exitCode: 0, timedOut: false, phases: [] }),
}));
vi.mock('../src/math/verifier', async original => ({
  ...(await original<typeof import('../src/math/verifier')>()),
  resolveMathematicsLakePackagesCache: () => undefined,
}));

describe('opt-in skill research CLI and pinned identity', () => {
  let example: ReturnType<typeof localExample>;
  let root: string;
  let output: string;
  let args: string[];
  const open = vi.fn(async () => {
    throw new Error('startup must never call a model');
  });
  const modules = { ...directSolverModules, M1: { ...directSolverModules.M1, open } };
  const repository = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  beforeEach(() => {
    example = localExample('skill-run-cli-');
    root = path.join(example.directory, 'runtime');
    fs.mkdirSync(root);
    fs.cpSync(path.join(repository, 'skills'), path.join(root, 'skills'), { recursive: true });
    output = path.join(example.directory, 'run.json');
    const task = path.join(example.directory, 'task.md'),
      build = path.join(example.directory, 'build.json');
    fs.writeFileSync(task, 'Prove the original example.');
    fs.writeFileSync(build, '{}');
    args = [
      '--workspace',
      example.workspace,
      '--task-file',
      task,
      '--build-manifest',
      build,
      '--output',
      output,
      '--startup-only',
    ];
    vi.stubEnv('DEEPSCIENTIST_MATH_ENV_FILE', path.join(example.directory, 'empty.env'));
    vi.stubEnv('DEEPSCIENTIST_MATH_PANTOGRAPH_MANIFEST', undefined);
    vi.stubEnv('DEEPSCIENTIST_MATH_PANTOGRAPH_SHA256', undefined);
    vi.stubEnv('DEEPSCIENTIST_MATH_CODEX_EXECUTABLE', process.execPath);
    vi.spyOn(console, 'log').mockImplementation(() => {});
    open.mockClear();
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllEnvs();
    fs.rmSync(example.directory, { recursive: true, force: true });
  });
  const state = () => readSolverRunState(output + '.runtime/state.json');
  const rejected = (reason: string) =>
    expect(
      vi
        .mocked(console.log)
        .mock.calls.map(([line]) => JSON.parse(String(line)))
        .filter(event => event.event === 'rejected'),
    ).toContainEqual(expect.objectContaining({ reason }));

  it('prepares one public solo writer and resumes its saved handoff policy', async () => {
    vi.spyOn(connectivity, 'checkCodexProviderConnectivity').mockResolvedValue({ status: 'reachable' });
    const profile = path.join(example.directory, 'offline-profile');
    fs.mkdirSync(profile);
    const flags = [...args, '--workers', '1', '--harness-profile', profile, '--codex', process.execPath];
    expect(await runSolver(flags, root, undefined, undefined, 'cli')).toBe(0);
    const saved = state();
    expect(saved).toMatchObject({
      researchMode: 'skill',
      coordination: 'independent',
      workerCount: 1,
      researchSkill: { name: 'theoremos-research', loading: 'native' },
      compactSoloResearch: true,
      originalTacticsEnabled: true,
      turns: 0,
    });
    for (const key of ['workers', 'cooperation', 'researchDelegation', 'threadId', 'savedEditChecks'])
      expect(saved).not.toHaveProperty(key);
    const projected = readMathAgentSkill(path.join(saved.worktree, '.agents/skills/theoremos-research/SKILL.md'));
    expect(researchSkillIdentity(projected)).toEqual(saved.researchSkill);
    prepareResearchSkill(root, saved.worktree, saved.researchSkill!, saved.problem);
    expect(() => assertSolverSources(saved.problem, saved.worktree)).not.toThrow();
    expect(git(example.workspace, ['rev-parse', 'HEAD'])).toBe(example.problem.baseCommit);
    writeSolverRunState(output + '.runtime/state.json', { ...saved, savedEditChecks: true });
    expect(await runSolver([...flags, '--resume'], root, undefined, undefined, 'cli')).toBe(0);
    expect(state()).toMatchObject({ runId: saved.runId, compactSoloResearch: true, savedEditChecks: true, turns: 0 });
  });

  it('freezes an explicit solo --codex selection and can still resume an unbound historical run', async () => {
    const profile = path.join(example.directory, 'offline-profile');
    fs.mkdirSync(profile);
    vi.stubEnv('CODEX_HOME', profile);
    const solo = [...args, '--workers', '1'];
    const explicit = [...solo, `--codex=${process.execPath}`];
    expect(await runSolver(explicit, root, modules, undefined, 'cli')).toBe(0);
    const saved = state();
    expect(saved.agentHarness).toMatchObject({ profile, executable: fs.realpathSync(process.execPath) });
    vi.stubEnv('DEEPSCIENTIST_MATH_CODEX_EXECUTABLE', '/missing-codex');
    expect(await runSolver([...solo, '--resume'], root, modules, undefined, 'cli')).toBe(0);
    expect(state().agentHarness).toEqual(saved.agentHarness);

    delete saved.agentHarness;
    writeSolverRunState(output + '.runtime/state.json', saved);
    expect(await runSolver([...explicit, '--resume'], root, modules, undefined, 'cli')).toBe(0);
    expect(state().agentHarness).toBeUndefined();
    expect(open).not.toHaveBeenCalled();
  });

  it('rejects a newly supplied continuation seed on resume without changing the saved run', async () => {
    const solo = [...args, '--workers', '1'];
    expect(await runSolver(solo, root, modules, undefined, 'cli')).toBe(0);
    const stateFile = output + '.runtime/state.json';
    writeSolverRunState(stateFile, { ...state(), phase: 'finished', turns: 1 });
    const original = fs.readFileSync(stateFile);
    const previousResult = fs.readFileSync(output);
    expect(
      await runSolver(
        [...solo, '--resume', '--continuation-source-run', path.join(example.directory, 'old.json')],
        root,
        modules,
        undefined,
        'cli',
      ),
    ).toBe(1);
    rejected('math_resume_continuation_changed');
    expect(fs.readFileSync(stateFile)).toEqual(original);
    expect(fs.readFileSync(output)).toEqual(previousResult);

    // Older versions saved the unsupported seed request before failing the resume.
    const staleSource = path.join(example.directory, 'old.json.runtime/state.json');
    writeSolverRunState(stateFile, { ...state(), pendingContinuationSource: staleSource });
    expect(
      await runSolver([...solo, '--resume', '--continuation-source-run', staleSource], root, modules, undefined, 'cli'),
    ).toBe(1);
    expect(state().pendingContinuationSource).toBe(staleSource);
    expect(await runSolver([...solo, '--resume'], root, modules, undefined, 'cli')).toBe(0);
    expect(state().pendingContinuationSource).toBeUndefined();
    expect(open).not.toHaveBeenCalled();
  });

  it('resumes a native team seed from the same path both before and after the seed completes', async () => {
    const profile = path.join(example.directory, 'offline-profile');
    fs.mkdirSync(profile);
    vi.stubEnv('CODEX_HOME', profile);
    const sourceOutput = path.join(example.directory, 'old.json');
    const sourceStateFile = `${sourceOutput}.runtime/state.json`;
    const seed = [...args, '--continuation-source-run', sourceOutput];
    // The first attempt cannot capture a source until its state file exists.
    expect(await runSolver(seed, root, modules, undefined, 'cli')).toBe(1);
    expect(state()).toMatchObject({ phase: 'prepared', pendingContinuationSource: sourceStateFile, turns: 0 });

    const source = args.map(arg => (arg === output ? sourceOutput : arg));
    expect(await runSolver(source, root, modules, undefined, 'cli')).toBe(0);
    const resume = [...args, '--resume', '--continuation-source-run'];
    expect(await runSolver([...resume, sourceStateFile], root, modules, undefined, 'cli')).toBe(0);
    const seeded = state();
    expect(seeded).toMatchObject({
      agentTeam: { transport: 'codex-shared' },
      continuationDigest: expect.any(String),
      phase: 'prepared',
      turns: 0,
    });
    expect(seeded.pendingContinuationSource).toBeUndefined();
    expect(await runSolver([...resume, sourceOutput], root, modules, undefined, 'cli')).toBe(0);
    expect(state().continuationDigest).toBe(seeded.continuationDigest);
    expect(open).not.toHaveBeenCalled();
  });

  it('accepts a missing historical method digest on resume only with default module objects', async () => {
    vi.spyOn(connectivity, 'checkCodexProviderConnectivity').mockResolvedValue({ status: 'reachable' });
    const profile = path.join(example.directory, 'offline-profile');
    fs.mkdirSync(profile);
    const flags = [...args, '--harness-profile', profile, '--codex', process.execPath];
    expect(await runSolver(flags, root)).toBe(0);
    const historical = state();
    delete historical.methodDigest;
    historical.coordination = 'cooperative';
    const stateFile = output + '.runtime/state.json';
    const resume = [...flags, '--resume'];
    for (const defaults of [undefined, directSolverModules]) {
      writeSolverRunState(stateFile, historical);
      expect(await runSolver(resume, root, defaults)).toBe(0);
      expect(state().runId).toBe(historical.runId);
    }
    writeSolverRunState(stateFile, historical);
    expect(await runSolver(resume, root, { ...directSolverModules })).toBe(1);
    rejected('math_resume_identity_changed');
  });

  const harnessArguments = () => {
    const profile = path.join(root, 'codex-profile');
    fs.mkdirSync(profile);
    fs.writeFileSync(path.join(profile, 'config.toml'), 'model="offline-fixture"\n');
    const executable = fs.realpathSync(process.execPath);
    return {
      profile,
      executable,
      flags: ['--harness-profile', profile, '--harness-executable', executable, '--skill-loading', 'file'],
    };
  };

  it('resumes an explicit file Skill and Codex binding without requiring the startup flags', async () => {
    const h = harnessArguments();
    expect(await runSolver([...args, ...h.flags, '--research-mode', 'skill'], root, modules)).toBe(0);
    const before = state();
    expect(before.agentHarness).toMatchObject({ id: 'codex', profile: h.profile, executable: h.executable });
    expect(await runSolver([...args, '--resume'], root, modules)).toBe(0);
    expect(before.researchSkill?.loading).toBe('file');
    expect(state()).toMatchObject({
      runId: before.runId,
      agentHarness: before.agentHarness,
      researchMode: 'skill',
      researchSkill: before.researchSkill,
      turns: 0,
    });
    expect(open).not.toHaveBeenCalled();
  });

  it('keeps retired run records readable and refuses to switch them to Codex on resume', async () => {
    const h = harnessArguments();
    expect(await runSolver([...args, ...h.flags, '--research-mode', 'skill'], root, modules)).toBe(0);
    const saved = state();
    saved.agentHarness = { ...saved.agentHarness!, id: 'claude-code' };
    writeSolverRunState(output + '.runtime/state.json', saved);
    expect(state().agentHarness?.id).toBe('claude-code');
    await expect(runSolver([...args, '--resume', '--harness', 'codex'], root, modules)).rejects.toThrow(
      'math_harness_retired',
    );
    expect(open).not.toHaveBeenCalled();
  });

  it.each([
    { flags: [], capacity: 4 },
    { flags: ['--skill-max-agents', '8'], capacity: 8 },
  ])(
    'pins an Agent-led team of $capacity including one Lead and restores it on resume',
    async ({ flags: capacityFlags, capacity }) => {
      const flags = [...args, '--research-mode', 'skill', '--skill-delegation', 'team', ...capacityFlags];
      const code = await runSolver(flags, root, modules);
      expect(code, vi.mocked(console.log).mock.calls.flat().join('\n')).toBe(0);
      const before = state();
      expect(before).toMatchObject({
        researchMode: 'skill',
        researchSkillWorkflow: 'full',
        researchDelegation: { mode: 'team', maxAgents: capacity },
        workerCount: 1,
        coordination: 'independent',
        researchSkill: { name: 'theoremos-research', loading: 'native' },
        turns: 0,
      });
      expect(before.workers).toBeUndefined();
      expect(before.cooperation).toBeUndefined();
      expect(before.researchDelegation).not.toHaveProperty('preferredProfiles');
      expect(before.nativeAgents).toBeUndefined();
      expect(before.threadId).toBeUndefined();
      expect(await runSolver([...args, '--resume'], root, modules)).toBe(0);
      expect(state()).toMatchObject({
        runId: before.runId,
        researchDelegation: before.researchDelegation,
        researchSkill: before.researchSkill,
        agentSessionPlan: before.agentSessionPlan,
        methodDigest: before.methodDigest,
        workerCount: 1,
        coordination: 'independent',
        turns: 0,
      });
      expect(open).not.toHaveBeenCalled();
    },
  );

  it('reports a shared team tail stop as a run limit with time remaining', async () => {
    let remainingMs = 900_000;
    vi.spyOn(ExecutionDeadline.prototype, 'remainingMs').mockImplementation(() => remainingMs);
    let turn = 0;
    const openWriter: typeof directSolverModules.M1.open = async () => ({
      threadId: 'offline-tail-stop',
      close: async () => {},
      interrupt: async () => {},
      stopForFreeze: async () => ({ status: 'stopped' }),
      run: async (_message, id, workspace, started) => {
        started(id);
        turn++;
        if (turn === 1) return 'checkpoint';
        if (turn === 2) fs.writeFileSync(path.join(workspace, 'RESEARCH.md'), 'The original targets remain open.\n');
        if (turn === 3) remainingMs = 30_000;
        return 'completed';
      },
    });
    const flags = [
      ...args.filter(arg => arg !== '--startup-only'),
      '--agent-team',
      '3',
      '--max-run-seconds',
      '900',
      '--max-turns',
      '8',
      '--codex',
      process.execPath,
    ];
    expect(await runSolver(flags, root, { ...modules, M1: { ...modules.M1, open: openWriter } })).toBe(4);
    expect(state().turns).toBe(3);
    expect(JSON.parse(fs.readFileSync(output, 'utf8'))).toMatchObject({
      status: 'limit_reached',
      evaluator: { status: 'skipped' },
    });
  });

  it('rejects the Westlake Chat bridge before saving a shared team run', async () => {
    const profile = path.join(example.directory, 'westlake-profile');
    prepareWestlakeProfile(profile, 'deepseek-flash', 'high');
    vi.stubEnv('THEOREMOS_CODEX_BACKEND_EXECUTABLE', path.join(example.directory, 'missing-native-backend'));
    expect(await runSolver([...args, '--agent-team', '3', '--harness-profile', profile], root, modules)).toBe(1);
    rejected(
      'math_westlake_native_team_unsupported: select a native-compatible Codex profile such as the Responses gateway.',
    );
    expect(fs.existsSync(output + '.runtime/state.json')).toBe(false);
    expect(open).not.toHaveBeenCalled();
  });

  it.each(['host-tools', 'native-agent-control'] as const)(
    'preserves a historical Westlake checkpoint with %s transport',
    async transport => {
      expect(await runSolver([...args, '--agent-team', '3', '--codex', process.execPath], root, modules)).toBe(0);
      const profile = path.join(example.directory, 'westlake-profile');
      prepareWestlakeProfile(profile, 'deepseek-flash', 'high');
      const saved = state();
      saved.agentHarness = bindResearchHarness('codex', process.execPath, profile);
      saved.agentTeam!.transport = transport;
      saved.agentSessionPlan = { ...saved.agentSessionPlan!, structuredOutput: 'validated-output-file' };
      const stateFile = output + '.runtime/state.json';
      writeSolverRunState(stateFile, saved);
      const original = fs.readFileSync(stateFile);
      await expect(runSolver([...args, '--resume'], root, modules, undefined, 'cli')).rejects.toThrow(
        'archive/isolated-codex-teams',
      );
      expect(fs.readFileSync(stateFile)).toEqual(original);
      expect(open).not.toHaveBeenCalled();
    },
  );

  it('does not resume a shared team record with host-managed workers', async () => {
    expect(await runSolver(args, root, modules, undefined, 'cli')).toBe(0);
    const saved = state();
    saved.agentTeam!.workers.push({
      id: 'historical-member',
      role: 'researcher',
      worktree: path.join(example.directory, 'member'),
      phase: 'prepared',
      status: 'idle',
      turns: 0,
      cursor: 0,
      seedCommit: saved.problem.baseCommit,
      tasks: [],
    });
    const stateFile = output + '.runtime/state.json';
    writeSolverRunState(stateFile, saved);
    const original = fs.readFileSync(stateFile);
    await expect(runSolver([...args, '--resume'], root, modules, undefined, 'cli')).rejects.toThrow(
      'math_legacy_collaboration_retired',
    );
    expect(fs.readFileSync(stateFile)).toEqual(original);
    expect(open).not.toHaveBeenCalled();
  });

  it('freezes optional profiles without filling seats and preserves them on resume', async () => {
    const team = [...args, '--research-mode', 'skill', '--skill-delegation', 'team', '--skill-max-agents', '8'];
    expect(
      await runSolver(
        [...team, '--skill-preferred-profiles', ' engineer,elementary-number-theory,D011 '],
        root,
        modules,
      ),
    ).toBe(0);
    const before = state();
    expect(before.researchDelegation).toEqual({ mode: 'team', maxAgents: 8, preferredProfiles: ['D011', 'engineer'] });
    expect(before.agentTeam!.workers).toEqual([]);
    expect(await runSolver([...args, '--resume'], root, modules)).toBe(0);
    expect(await runSolver([...args, '--resume', '--skill-preferred-profiles', 'D011,engineer'], root, modules)).toBe(
      0,
    );
    expect(await runSolver([...args, '--resume', '--skill-preferred-profiles', 'reviewer'], root, modules)).toBe(1);
    rejected('math_resume_research_strategy_changed');
    expect(state()).toMatchObject({ runId: before.runId, researchDelegation: before.researchDelegation, turns: 0 });
    expect(open).not.toHaveBeenCalled();
  });

  it('rejects a reserved profile before creating a team checkpoint', async () => {
    const flags = [
      ...args,
      '--research-mode',
      'skill',
      '--skill-delegation',
      'team',
      '--skill-preferred-profiles',
      'engineer,lead',
    ];
    expect(await runSolver(flags, root, modules)).toBe(1);
    rejected('math_team_preferred_profile_invalid: "lead"');
    expect(fs.existsSync(output + '.runtime/state.json')).toBe(false);
    expect(open).not.toHaveBeenCalled();
  });

  it('reuses frozen personal knowledge without the CLI file and rejects a changed body on resume', async () => {
    const file = path.join(example.directory, 'personal-cards.json');
    const card = {
      assetId: 'specialist',
      name: 'User specialist',
      version: '1',
      digest: 'a'.repeat(64),
      summary: 'Introduces the relevant structures.',
      knowledge: 'Definition and assumptions from the selected release.',
    };
    fs.writeFileSync(file, JSON.stringify([card]));
    expect(
      await runSolver(
        [...args, '--research-mode', 'skill', '--skill-delegation', 'team', '--skill-expert-cards-file', file],
        root,
        modules,
      ),
    ).toBe(0);
    expect(state().researchDelegation).toMatchObject({ personalExperts: { cards: [card] } });
    fs.unlinkSync(file);
    expect(await runSolver([...args, '--resume'], root, modules)).toBe(0);
    fs.writeFileSync(file, JSON.stringify([{ ...card, knowledge: 'Changed without a new release.' }]));
    expect(await runSolver([...args, '--resume', '--skill-expert-cards-file', file], root, modules)).toBe(1);
    rejected('math_resume_research_strategy_changed');
    expect(open).not.toHaveBeenCalled();
  });

  it.each([{ initial: 'team', changes: ['--skill-max-agents', '2'] }])(
    'rejects changing frozen $initial delegation through $changes on resume',
    async ({ initial, changes }) => {
      expect(
        await runSolver(
          [...args, '--research-mode', 'skill', '--skill-delegation', initial, '--skill-max-agents', '3'],
          root,
          modules,
        ),
      ).toBe(0);
      const before = state();
      expect(await runSolver([...args, '--resume', ...changes], root, modules)).toBe(1);
      rejected('math_resume_research_strategy_changed');
      expect(state()).toMatchObject({ runId: before.runId, researchDelegation: before.researchDelegation, turns: 0 });
      expect(open).not.toHaveBeenCalled();
    },
  );

  it.each(
    [
      ['--coordination', 'cooperative'],
      ['--module-plan', 'unused-team-plan.json'],
    ].map(flags => ({ flags })),
  )('rejects host-controlled team configuration $flags before opening any session', async ({ flags }) => {
    await expect(
      runSolver(
        [...args, '--research-mode', 'skill', '--skill-delegation', 'team', '--skill-max-agents', '3', ...flags],
        root,
        modules,
      ),
    ).rejects.toThrow('math_team_requires_single_lead');
    expect(open).not.toHaveBeenCalled();
    expect(fs.existsSync(output + '.runtime/state.json')).toBe(false);
  });

  it.each([
    ['--workers', '2'],
    ['--coordination', 'cooperative'],
    ['--skill-delegation', 'read-only'],
  ])('rejects retired execution flag %s before starting or writing a run', async (...flags) => {
    await expect(runSolver([...args, ...flags], root, modules)).rejects.toThrow('math_legacy_collaboration_retired');
    expect(fs.existsSync(output + '.runtime/state.json')).toBe(false);
    expect(open).not.toHaveBeenCalled();
  });

  it.each(['fixed workers', 'completed portfolio'] as const)(
    'keeps history readable and rejects resuming %s',
    async mode => {
      expect(await runSolver(args, root, modules)).toBe(0);
      const historical = state();
      if (mode === 'fixed workers') {
        historical.workerCount = 2;
        historical.coordination = 'cooperative';
      } else historical.portfolioExploration = { phase: 'completed', durationMs: 1000, scouts: [] };
      const stateFile = output + '.runtime/state.json';
      writeSolverRunState(stateFile, historical);
      const original = fs.readFileSync(stateFile);
      expect(state()).toMatchObject({
        runId: historical.runId,
        coordination: historical.coordination,
        workerCount: historical.workerCount,
        ...(historical.portfolioExploration ? { portfolioExploration: historical.portfolioExploration } : {}),
      });
      await expect(runSolver([...args, '--resume'], root, modules, undefined, 'cli')).rejects.toThrow(
        'math_legacy_collaboration_retired',
      );
      expect(fs.readFileSync(stateFile)).toEqual(original);
      expect(open).not.toHaveBeenCalled();
    },
  );

  it.each([false, true])('defaults public CLI runs to a native team, with optional approval %s', async required => {
    const flags = [...args, ...(required ? ['--plan-approval'] : [])];
    expect(await runSolver(flags, root, modules, undefined, 'cli')).toBe(0);
    const saved = state();
    expect(saved).toMatchObject({
      agentTeam: { transport: 'codex-shared' },
      researchDelegation: { mode: 'team', maxAgents: 4 },
      workerCount: 1,
      turns: 0,
    });
    expect(Boolean(saved.planApproval)).toBe(required);
    expect(await runSolver([...args, '--resume'], root, modules, undefined, 'cli')).toBe(0);
    expect(state().runId).toBe(saved.runId);
    expect(open).not.toHaveBeenCalled();
  });

  it('rejects --workers 1 when new or saved public research delegates to a team', async () => {
    for (const team of [
      ['--agent-team', '4'],
      ['--skill-delegation', 'team'],
    ])
      await expect(runSolver([...args, '--workers', '1', ...team], root, modules, undefined, 'cli')).rejects.toThrow(
        '--workers 1 requires a solo run',
      );
    const stateFile = output + '.runtime/state.json';
    expect(fs.existsSync(stateFile)).toBe(false);

    expect(await runSolver(args, root, modules, undefined, 'cli')).toBe(0);
    const original = fs.readFileSync(stateFile);
    await expect(runSolver([...args, '--resume', '--workers', '1'], root, modules, undefined, 'cli')).rejects.toThrow(
      '--workers 1 requires a solo run',
    );
    expect(fs.readFileSync(stateFile)).toEqual(original);
    expect(open).not.toHaveBeenCalled();
  });

  it('keeps explicit native Skill loading for public solo runs', async () => {
    const flags = [...args, '--workers', '1', '--skill-loading', 'native'];
    expect(await runSolver(flags, root, modules, undefined, 'cli')).toBe(0);
    const before = state();
    expect(before.researchMode).toBe('skill');
    expect(before.researchDelegation).toBeUndefined();
    expect(before.researchSkill?.loading).toBe('native');
    expect(before.compactSoloResearch).toBeUndefined();
    expect(await runSolver([...args, '--resume'], root, modules, undefined, 'cli')).toBe(0);
    expect(state().runId).toBe(before.runId);
    expect(state().compactSoloResearch).toBe(before.compactSoloResearch);
    expect(open).not.toHaveBeenCalled();
  });

  it('rejects a retired executor before creating a run', async () => {
    await expect(runSolver([...args, '--harness', 'opencode'], root, modules)).rejects.toThrow('math_harness_retired');
    expect(open).not.toHaveBeenCalled();
    await expect(runSolver([...args, '--common-research-skill', 'native'], root, modules)).rejects.toThrow(
      'math_legacy_collaboration_retired',
    );
    expect(fs.existsSync(output + '.runtime/state.json')).toBe(false);
  });

  it.each(
    [
      ['--skill-max-agents', '3'],
      ['--skill-preferred-profiles', 'engineer'],
      ['--research-mode', 'skill', '--skill-delegation', 'team', '--skill-max-agents', '9'],
    ].map(flags => ({ flags })),
  )('rejects an incompatible optional research capability $flags', async ({ flags }) => {
    await expect(runSolver([...args, ...flags], root, modules)).rejects.toThrow(/invalid --/u);
    expect(open).not.toHaveBeenCalled();
  });

  it('rejects changing strategy or loading mode on a saved run', async () => {
    expect(await runSolver([...args, '--research-mode', 'skill'], root, modules)).toBe(0);
    expect(await runSolver([...args, '--resume', '--skill-loading', 'file'], root, modules)).toBe(1);
    rejected('math_resume_research_strategy_changed');
    expect(
      await runSolver(
        [...args, '--resume', '--research-mode', 'legacy', '--workers', '1', '--coordination', 'independent'],
        root,
        modules,
      ),
    ).toBe(1);
    rejected('math_resume_research_strategy_changed');
  });

  it('keeps old Skill checkpoints on their frozen single-researcher workflow', async () => {
    expect(await runSolver([...args, '--research-mode', 'skill'], root, modules)).toBe(0);
    const historical = state();
    delete historical.researchSkillWorkflow;
    delete historical.agentSessionPlan;
    writeSolverRunState(output + '.runtime/state.json', historical);
    expect(await runSolver([...args, '--resume'], root, modules)).toBe(0);
    expect(state().researchSkillWorkflow).toBeUndefined();
    expect(state().agentSessionPlan).toBeUndefined();
    await expect(runSolver([...args, '--resume', '--workers', '2'], root, modules)).rejects.toThrow(
      'math_legacy_collaboration_retired',
    );
    expect(open).not.toHaveBeenCalled();
  });

  it('rejects a changed frozen execution plan instead of silently selecting another fallback on resume', async () => {
    expect(await runSolver([...args, '--research-mode', 'skill'], root, modules)).toBe(0);
    const changed = state();
    changed.agentSessionPlan!.continuation = 'source-context';
    writeSolverRunState(output + '.runtime/state.json', changed);
    expect(await runSolver([...args, '--resume'], root, modules)).toBe(1);
    rejected('math_resume_session_plan_changed');
    expect(open).not.toHaveBeenCalled();
  });

  it('rejects approval on a solo run', async () => {
    await expect(runSolver([...args, '--research-mode', 'skill', '--plan-approval'], root, modules)).rejects.toThrow(
      '--plan-approval requires a native team',
    );
  });

  it('rejects modified references on resume rather than silently refreshing a live strategy', async () => {
    expect(await runSolver([...args, '--research-mode', 'skill'], root, modules)).toBe(0);
    fs.appendFileSync(path.join(root, 'skills/theoremos-research/references/lean.md'), '\nChanged instructions.\n');
    expect(await runSolver([...args, '--resume'], root, modules)).toBe(1);
    rejected('math_resume_research_strategy_changed');
    expect(open).not.toHaveBeenCalled();
  });

  it('does not overwrite a changed projected skill and does not permit unrelated agent configuration', async () => {
    const skill = readMathAgentSkill(path.join(root, 'skills/theoremos-research/SKILL.md'));
    const projected = prepareResearchSkill(root, example.workspace, researchSkillIdentity(skill));
    fs.chmodSync(projected.path, 0o600);
    fs.appendFileSync(projected.path, '\nChanged.\n');
    expect(() => prepareResearchSkill(root, example.workspace, researchSkillIdentity(skill))).toThrow(
      'math_research_skill_changed',
    );
    fs.writeFileSync(path.join(example.workspace, '.agents/config.toml'), 'untrusted = true\n');
    expect(() => assertSolverSources(example.problem, example.workspace)).toThrow();
  });

  it('retries an interrupted first projection without exposing a partial installed skill', () => {
    const skill = readMathAgentSkill(path.join(root, 'skills/theoremos-research/SKILL.md'));
    vi.spyOn(fs, 'cpSync').mockImplementationOnce((source, destination) => {
      fs.mkdirSync(destination, { recursive: true });
      fs.copyFileSync(path.join(String(source), 'SKILL.md'), path.join(String(destination), 'SKILL.md'));
      throw new Error('fixture_copy_interrupted');
    });
    expect(() => prepareResearchSkill(root, example.workspace, researchSkillIdentity(skill), example.problem)).toThrow(
      'fixture_copy_interrupted',
    );
    expect(fs.existsSync(path.join(example.workspace, '.agents/skills/theoremos-research'))).toBe(false);
    const projected = prepareResearchSkill(root, example.workspace, researchSkillIdentity(skill), example.problem);
    expect(researchSkillIdentity(projected)).toEqual(researchSkillIdentity(skill));
    expect(() => assertSolverSources(example.problem, example.workspace)).not.toThrow();
  });

  it('projects and reuses the complete pinned skill in an actual Bun process', () => {
    const skill = readMathAgentSkill(path.join(root, 'skills/theoremos-research/SKILL.md'));
    const child = spawnSync(
      'bun',
      [
        '--eval',
        `
      import { prepareResearchSkill, researchSkillIdentity } from ${JSON.stringify(path.join(repository, 'src/solver/researchSkill.ts'))};
      const root=${JSON.stringify(root)}, worktree=${JSON.stringify(example.workspace)}, expected=${JSON.stringify(researchSkillIdentity(skill))};
      const first=prepareResearchSkill(root,worktree,expected);
      const second=prepareResearchSkill(root,worktree,expected);
      console.log(JSON.stringify({first:researchSkillIdentity(first),second:researchSkillIdentity(second)}));
    `,
      ],
      { encoding: 'utf8', timeout: 10_000 },
    );
    expect(child.error).toBeUndefined();
    expect(child.status, child.stderr).toBe(0);
    expect(JSON.parse(child.stdout)).toEqual({
      first: researchSkillIdentity(skill),
      second: researchSkillIdentity(skill),
    });
    const projected = prepareResearchSkill(root, example.workspace, researchSkillIdentity(skill), example.problem);
    expect(fs.statSync(projected.path).mode & 0o777).toBe(0o400);
    expect(() => assertSolverSources(example.problem, example.workspace)).not.toThrow();
  });

  it.skipIf(process.platform !== 'linux')(
    'resumes after SIGKILL during the first skill copy with no partial installed identity',
    () => {
      const skill = readMathAgentSkill(path.join(root, 'skills/theoremos-research/SKILL.md'));
      const child = spawnSync(
        'bun',
        [
          '--eval',
          `
      import fs from 'node:fs';
      import path from 'node:path';
      import { prepareResearchSkill } from ${JSON.stringify(path.join(repository, 'src/solver/researchSkill.ts'))};
      fs.cpSync = (source, destination) => {
        fs.mkdirSync(destination, { recursive: true });
        fs.copyFileSync(path.join(source, 'SKILL.md'), path.join(destination, 'SKILL.md'));
        process.kill(process.pid, 'SIGKILL');
      };
      prepareResearchSkill(${JSON.stringify(root)}, ${JSON.stringify(example.workspace)}, ${JSON.stringify(researchSkillIdentity(skill))});
    `,
        ],
        { encoding: 'utf8', timeout: 10_000 },
      );
      expect(child.error).toBeUndefined();
      expect(child.signal, child.stderr).toBe('SIGKILL');
      expect(fs.existsSync(path.join(example.workspace, '.agents/skills/theoremos-research'))).toBe(false);
      const projected = prepareResearchSkill(root, example.workspace, researchSkillIdentity(skill), example.problem);
      expect(researchSkillIdentity(projected)).toEqual(researchSkillIdentity(skill));
      expect(() => assertSolverSources(example.problem, example.workspace)).not.toThrow();
    },
  );

  it('does not publish a copied skill whose references changed during projection', () => {
    const skill = readMathAgentSkill(path.join(root, 'skills/theoremos-research/SKILL.md'));
    const copy = fs.cpSync;
    vi.spyOn(fs, 'cpSync').mockImplementationOnce((source, destination, options) => {
      copy(source, destination, options);
      fs.appendFileSync(path.join(String(destination), 'references/lean.md'), '\nChanged while copying.\n');
    });
    expect(() => prepareResearchSkill(root, example.workspace, researchSkillIdentity(skill), example.problem)).toThrow(
      'math_research_skill_changed',
    );
    expect(fs.existsSync(path.join(example.workspace, '.agents/skills/theoremos-research'))).toBe(false);
    expect(() =>
      prepareResearchSkill(root, example.workspace, researchSkillIdentity(skill), example.problem),
    ).not.toThrow();
  });

  it('keeps legacy source ownership strict for an unpinned skill directory', () => {
    const skill = readMathAgentSkill(path.join(root, 'skills/theoremos-research/SKILL.md'));
    prepareResearchSkill(root, example.workspace, researchSkillIdentity(skill));
    expect(() => assertSolverSources(example.problem, example.workspace)).toThrow();
    prepareResearchSkill(root, example.workspace, researchSkillIdentity(skill), example.problem);
    expect(() => assertSolverSources(example.problem, example.workspace)).not.toThrow();
  });
});
