import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { runLeanTacticProbe, type LeanTacticProbeInput } from '../src/math/leanTacticProbe';
import { PANTOGRAPH_MANIFEST_ENV } from '../src/math/pantographSession';
import { makeTacticProbeFixture } from './fixtures/tacticProbe';

const lease = vi.hoisted(() => ({ acquire: vi.fn(), release: vi.fn() }));
vi.mock('../src/math/mathProofEnvironment', async importOriginal => ({
  ...(await importOriginal<typeof import('../src/math/mathProofEnvironment')>()),
  acquireMathProofEnvironmentLease: lease.acquire,
}));

let directory: string;
let fixture: ReturnType<typeof makeTacticProbeFixture>;
beforeEach(() => {
  directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-tactic-probe-')));
  fixture = makeTacticProbeFixture(directory);
  lease.release.mockReset().mockResolvedValue(undefined);
  lease.acquire.mockReset().mockResolvedValue({ packagesRoot: fixture.packages, release: lease.release });
});
afterEach(() => fs.rmSync(directory, { recursive: true, force: true }));

const run = (input: Partial<LeanTacticProbeInput> = {}) =>
  runLeanTacticProbe({
    projectRoot: fixture.project,
    file: 'Probe.lean',
    declaration: 'Fixture.target',
    branches: [{ tactics: ['rfl'] }],
    env: fixture.env,
    ...input,
  });
const requestsFor = (cmd: string) => fixture.requests().filter(request => request.cmd === cmd);
const expectClosedChildAndLease = () => {
  const pid = Number(fs.readFileSync(fixture.pidFile, 'utf8'));
  expect(() => process.kill(pid, 0)).toThrow(/ESRCH/u);
  expect(lease.acquire).toHaveBeenCalledTimes(1);
  expect(lease.release).toHaveBeenCalledTimes(1);
};

it('elaborates one proof-erased declaration prefix and shares its warm root across tactic sequences', async () => {
  const result = await run({
    branches: [
      { name: 'multi', tactics: ['intro n', 'exact?'] },
      { name: 'partial', tactics: ['intro n'] },
    ],
  });
  const remainingGoals = ['n : Nat\n⊢ n + 0 = n'];
  expect(result).toMatchObject({
    advisory: true,
    classification: 'closed',
    initialGoals: ['⊢ (n : Nat) → n + 0 = n'],
    branches: [
      {
        name: 'multi',
        classification: 'closed',
        proofScript: 'by\n  intro n\n  exact?',
        steps: [{ remainingGoals }, { remainingGoals: [], messages: ['Try this: exact Nat.add_zero n'] }],
      },
      { name: 'partial', classification: 'progressed', steps: [{ remainingGoals }] },
    ],
  });
  expect(requestsFor('options.set')).toEqual([
    {
      cmd: 'options.set',
      payload: expect.objectContaining({ printJsonPretty: false, automaticMode: true, noRepeat: false }),
    },
  ]);
  const frontend = requestsFor('frontend.process');
  expect(frontend).toEqual([
    {
      cmd: 'frontend.process',
      payload: { file: expect.any(String), readHeader: true, inheritEnv: true, newConstants: false },
    },
  ]);
  const prefix = frontend[0].payload.file;
  expect(prefix).toContain('import Mathlib\nopen Nat\nnamespace Fixture\n');
  expect(prefix).toContain('def keepDefinition (n : Nat) := n + 0');
  expect(prefix).toContain('theorem prior : True');
  expect(prefix).toContain('(n : Nat) : keepDefinition n = n');
  expect(prefix).not.toMatch(/brokenPriorProof|brokenTargetProof|badLaterCommand/u);
  expect(requestsFor('goal.start')).toEqual([
    { cmd: 'goal.start', payload: { copyFrom: '_theoremosTacticProbeTarget' } },
  ]);
  expect(requestsFor('goal.tactic').map(request => request.payload)).toEqual([
    { stateId: 7, goalId: 0, tactic: 'intro n' },
    { stateId: 8, goalId: 0, tactic: 'exact?' },
    { stateId: 7, goalId: 0, tactic: 'intro n' },
  ]);
  expect(requestsFor('goal.print').some(request => request.payload.stateId === 9)).toBe(true);
  expectClosedChildAndLease();
});

it.each([undefined, 'Fixture.target'])('starts an explicit goal with context %s', async context => {
  const goal = context ? 'keepDefinition 0 = 0' : 'True';
  const result = await run({ declaration: undefined, goal, context, branches: [{ tactics: ['intro n'] }] });
  expect(result.classification).toBe('progressed');
  expect(requestsFor('goal.start')).toEqual([{ cmd: 'goal.start', payload: { expr: goal } }]);
  const prefix = requestsFor('frontend.process')[0].payload.file;
  expect(prefix).toContain('import Mathlib');
  expect(prefix).not.toMatch(/theorem target|brokenPriorProof|badLaterCommand/u);
  if (context) expect(prefix).toContain('def keepDefinition');
  else expect(prefix).not.toContain('def keepDefinition');
  expectClosedChildAndLease();
});

it('rejects forbidden syntax and proofs with unsafe, sorry, metavariable, or temporary root dependencies', async () => {
  const forbidden = ['sorry', 'admit', 'native_decide', 'exact unsafe', 'run_cmd skip', '#eval 1'];
  const tainted = ['taintProofA', 'taintProofB', 'close-mvar', 'close-carrier'];
  const result = await run({ branches: [...forbidden, ...tainted].map(tactic => ({ tactics: [tactic] })) });
  expect(result.classification).toBe('failed');
  expect(result.branches).toHaveLength(forbidden.length + tainted.length);
  expect(result.branches.every(branch => branch.classification === 'rejected' && !branch.proofScript)).toBe(true);
  expect(requestsFor('goal.tactic').map(request => request.payload.tactic)).toEqual(tainted);
  expectClosedChildAndLease();
});

it('adds a bounded preset battery without rerunning explicitly requested single tactics', async () => {
  const result = await run({ suggest: true, branches: [{ tactics: ['rfl'] }, { tactics: ['simp'] }] });
  const tactics = requestsFor('goal.tactic').map(request => request.payload.tactic);
  expect(tactics).toEqual(['rfl', 'simp', 'omega', 'decide', 'aesop', 'linarith', 'ring', 'exact?', 'apply?', 'grind']);
  expect(result.branches).toHaveLength(tactics.length);
  expectClosedChildAndLease();
});

it('caps branch counts, tactic counts, and UTF-8 tactic bytes before launching the backend', async () => {
  for (const branches of [
    Array.from({ length: 33 }, () => ({ tactics: ['rfl'] })),
    [{ tactics: Array.from({ length: 33 }, () => 'rfl') }],
    [{ tactics: ['λ'.repeat(6001)] }],
  ]) {
    expect(await run({ branches })).toMatchObject({ advisory: true, classification: 'usage' });
  }
  expect(lease.acquire).not.toHaveBeenCalled();
  expect(fs.existsSync(fixture.pidFile)).toBe(false);
});

it('bounds large goal and diagnostic response output and continues probing', async () => {
  const result = await run({
    branches: [{ tactics: Array.from({ length: 24 }, () => 'flood') }, { tactics: ['rfl'] }],
  });
  expect(result).toMatchObject({ classification: 'closed', truncated: true });
  expect(Buffer.byteLength(JSON.stringify(result))).toBeLessThan(70_000);
  expect(result.branches[1].proofScript).toBe('by\n  rfl');
  expectClosedChildAndLease();
});

it('returns an advisory recovery result when Pantograph is unconfigured', async () => {
  const env = { ...fixture.env };
  delete env[PANTOGRAPH_MANIFEST_ENV];
  expect(await run({ env })).toMatchObject({
    classification: 'backend-unavailable',
    advisory: true,
    error: { code: 'pantograph_backend_unavailable', recovery: expect.stringContaining('check-lean') },
  });
  expect(lease.acquire).not.toHaveBeenCalled();
  expect(fs.existsSync(fixture.pidFile)).toBe(false);
});

it('honors source constraints before acquiring a lease', async () => {
  fs.mkdirSync(path.join(fixture.project, '.lake'));
  fs.writeFileSync(
    path.join(fixture.project, '.lake/source-constraints.json'),
    JSON.stringify({ trustedFiles: { 'Probe.lean': '0'.repeat(64) }, declarations: {}, sourceStructure: {} }),
  );
  expect(await run()).toMatchObject({ classification: 'source', error: { message: 'math_trusted_source_changed' } });
  expect(lease.acquire).not.toHaveBeenCalled();
  expect(fs.existsSync(fixture.pidFile)).toBe(false);
});

it('reports prefix diagnostics and reaps the backend before returning', async () => {
  expect(await run({ env: { ...fixture.env, FIXTURE_MODE: 'prefix-error' } })).toMatchObject({
    classification: 'error',
    error: { code: 'lean_tactic_probe_prefix_failed', message: 'fixture prefix failed' },
  });
  expect(requestsFor('goal.start')).toHaveLength(0);
  expectClosedChildAndLease();
});

it('captures tactic failures and keeps evaluating other branches in the same process', async () => {
  const result = await run({ branches: [{ tactics: ['fail'] }, { tactics: ['parse-fail'] }, { tactics: ['rfl'] }] });
  expect(result).toMatchObject({
    classification: 'closed',
    branches: [
      { classification: 'failed', steps: [{ error: expect.stringContaining('fixture tactic failed') }] },
      { classification: 'failed', steps: [{ error: 'fixture parse failed' }] },
      { classification: 'closed' },
    ],
  });
  expectClosedChildAndLease();
});

it('retains evaluated branches and reaps the backend on deadline', async () => {
  const result = await run({ timeoutMs: 1500, branches: [{ tactics: ['rfl'] }, { tactics: ['hang'] }] });
  expect(result).toMatchObject({
    classification: 'timeout',
    branches: [{ classification: 'closed', proofScript: 'by\n  rfl' }, { classification: 'timeout' }],
  });
  expectClosedChildAndLease();
});

it('reaps the backend and releases the lease when cancelled during a tactic', async () => {
  const controller = new AbortController();
  const pending = run({ signal: controller.signal, timeoutMs: 5000, branches: [{ tactics: ['hang'] }] });
  try {
    await vi.waitFor(() => expect(requestsFor('goal.tactic')).toHaveLength(1));
  } finally {
    controller.abort();
    await pending;
  }
  expect(await pending).toMatchObject({ classification: 'cancelled', branches: [{ classification: 'cancelled' }] });
  expectClosedChildAndLease();
});
