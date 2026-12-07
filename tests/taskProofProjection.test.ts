import {
  VerificationCheckpointError,
  withVerificationCheckpoints,
  type VerificationCheckpoint,
} from '../src/solver/verificationCheckpoint';
import fs from 'node:fs';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { LOCAL_EXAMPLE_PROOF } from '../src/math/localExample';
import * as leanSource from '../src/math/leanSource';
import type { MathematicsVerifierBatchRequest } from '../src/math/verifier';
import {
  checkTaskProofs,
  createTaskSourceProjector,
  isAttributedTaskProof,
  type TaskProofRequest,
} from '../src/solver/cooperativeProof';
import * as problemApi from '../src/solver/problem';
import { commitSolverSources, git, type SolverProblem } from '../src/solver/problem';
import { taskVersion, type CooperativeTask } from '../src/solver/tasks';
import { localExample } from './helpers/solver';
import { receiptBatch } from './helpers/verifier';

const host = vi.hoisted(() => ({ verify: vi.fn() }));
vi.mock('../src/math/verifier', async importOriginal => ({
  ...(await importOriginal<typeof import('../src/math/verifier')>()),
  checkManyFormalVerifications: host.verify,
}));

const verified = (input: MathematicsVerifierBatchRequest) =>
  receiptBatch(input, { sessionId: 'cache-fixture', receiptId: index => `receipt-${input.targetCommit}-${index}` });
describe('task proof projection', () => {
  let directory: string, workspace: string, project: string, problem: SolverProblem, seedCommit: string, commit: string;
  let tasks: CooperativeTask[], requests: TaskProofRequest[], env: NodeJS.ProcessEnv, signal: AbortSignal;
  const request = (task: CooperativeTask, retainedGoals: string[] = []): TaskProofRequest => ({
    task,
    retainedGoals,
    assignment: { taskId: task.id, taskDigest: taskVersion(task), workerId: 'solver', seedCommit },
  });
  const check = (
    options: {
      requests?: TaskProofRequest[];
      sourceCommit?: string;
      problem?: SolverProblem;
      env?: NodeJS.ProcessEnv;
      environmentDigest?: string;
      signal?: AbortSignal;
      timeoutMs?: number;
    } = {},
  ) =>
    checkTaskProofs(
      options.problem ?? problem,
      workspace,
      options.sourceCommit ?? commit,
      options.requests ?? requests,
      options.env ?? env,
      options.signal ?? signal,
      options.timeoutMs ?? 180000,
      options.environmentDigest ?? 'current-environment',
    );
  const recommit = () => {
    git(workspace, [
      '-c',
      'user.name=Fixture',
      '-c',
      'user.email=fixture@localhost',
      'commit',
      '--allow-empty',
      '--no-gpg-sign',
      '--quiet',
      '-m',
      'Equivalent source snapshot',
    ]);
    return git(workspace, ['rev-parse', 'HEAD']);
  };
  beforeEach(() => {
    host.verify.mockReset().mockImplementation(async input => verified(input));
    const example = localExample('task-proof-cache-');
    ({ directory, workspace, problem } = example);
    project = example.receipt.projectRoot;
    const file = path.join(project, 'Submission.lean');
    fs.writeFileSync(file, LOCAL_EXAMPLE_PROOF);
    seedCommit = commitSolverSources(problem, workspace);
    fs.writeFileSync(
      file,
      LOCAL_EXAMPLE_PROOF.replace(
        'theorem add_zero',
        'lemma first : True := by trivial\nlemma second : True := by trivial\n\ntheorem add_zero',
      ),
    );
    commit = commitSolverSources(problem, workspace);
    tasks = ['first', 'second'].map(name => ({
      id: name,
      kind: 'lemma',
      objective: `Prove ${name}.`,
      proofPath: 'Submission.lean',
      theoremName: `Tutorial.${name}`,
      type: 'True',
      dependsOn: [],
      revision: 0,
    }));
    requests = [request(tasks[0]!)];
    env = { DEEPSCIENTIST_MATH_ENV_FILE: path.join(directory, 'math.env'), PATH: '/usr/bin:/bin' };
    signal = new AbortController().signal;
  });
  afterEach(() => {
    vi.restoreAllMocks();
    fs.rmSync(directory, { recursive: true, force: true });
  });

  it('rejects a restored declaration-header type before generating a host query or invoking Lean', async () => {
    const malformed = { ...tasks[0]!, type: 'theorem Tutorial.first : True' };
    await expect(check({ requests: [request(malformed)] })).rejects.toThrow('math_task_type_invalid\nTask first');
    expect(host.verify).not.toHaveBeenCalled();
  });

  it('rejects malformed conditional dependency types at both projection and proof-check boundaries', async () => {
    const task = { ...tasks[0]!, conditional: true, dependsOn: ['second'] };
    const dependency = { ...tasks[1]!, type: 'theorem Tutorial.second : True' };
    const projector = createTaskSourceProjector(problem, workspace, commit);
    expect(() => projector(task, [], [dependency])).toThrow('math_task_type_invalid\nTask second');
    const conditional = {
      ...request(task),
      conditions: [dependency],
      assignment: {
        ...request(task).assignment,
        dependencies: [{ taskId: dependency.id, taskDigest: taskVersion(dependency) }],
      },
    };
    await expect(check({ requests: [conditional] })).rejects.toThrow('math_task_type_invalid\nTask second');
    expect(host.verify).not.toHaveBeenCalled();
    expect(fs.readFileSync(path.join(project, 'Submission.lean'), 'utf8')).not.toContain(': theorem');
  });

  it('resumes an expired projected check with the same candidate and fresh receipts', async () => {
    const checkpoints: VerificationCheckpoint[] = [];
    const context = {
      environmentDigest: 'fixture-environment',
      problemReceiptDigest: problem.receiptDigest,
      checkpoints,
      save: () => {},
      emit: () => {},
    };
    host.verify.mockImplementationOnce(async input => {
      const batch = verified(input);
      return {
        ...batch,
        status: 'blocked',
        results: batch.results.map(result => ({ ...result, status: 'blocked', error: 'Lean verification timed out.' })),
      };
    });
    await expect(withVerificationCheckpoints(context, () => check())).rejects.toBeInstanceOf(
      VerificationCheckpointError,
    );
    expect(signal.aborted).toBe(false);
    const proofs = await withVerificationCheckpoints(context, () => check());
    expect(host.verify).toHaveBeenCalledTimes(2);
    expect(host.verify.mock.calls[0]![0].timeoutMs).toBe(180000);
    expect(host.verify.mock.calls[1]![0].timeoutMs).toBe(360000);
    expect(proofs[0]!.passed).toBe(true);
    expect(isAttributedTaskProof(proofs[0]!)).toBe(true);
  });

  it('preserves unlimited verification', async () => {
    const [proof] = await check({ timeoutMs: Infinity });
    expect(proof!.passed).toBe(true);
    expect(host.verify.mock.calls[0]![0].timeoutMs).toBe(Infinity);
  });

  it('checks source ownership before invoking Lean', async () => {
    await check();
    fs.writeFileSync(path.join(workspace, 'outside-scope.txt'), 'not owned\n');
    git(workspace, ['add', '--', 'outside-scope.txt']);
    const changedCommit = recommit();
    await expect(check({ sourceCommit: changedCommit })).rejects.toThrow('math_source_outside_ownership');
    expect(host.verify).toHaveBeenCalledOnce();
  });

  it('rechecks changed explicit premises and retains their exact task versions', async () => {
    const task = { ...tasks[0]!, conditional: true },
      dependency = tasks[1]!;
    const input = request(task);
    input.assignment.dependencies = [{ taskId: dependency.id, taskDigest: taskVersion(dependency) }];
    await check({ requests: [{ ...input, conditions: [] }] });
    const next = await check({ requests: [{ ...input, conditions: [dependency] }] });
    expect(next[0]!.conditions).toEqual(input.assignment.dependencies);
    const changed = { ...dependency, type: 'True -> True' };
    await check({
      requests: [
        {
          ...input,
          conditions: [changed],
          assignment: { ...input.assignment, dependencies: [{ taskId: changed.id, taskDigest: taskVersion(changed) }] },
        },
      ],
    });
    expect(host.verify).toHaveBeenCalledTimes(3);
  });

  it('rechecks conditional permissions and dependency versions', async () => {
    const task = { ...tasks[0]!, conditional: true },
      dependency = tasks[1]!;
    const input = { ...request(task), conditions: [dependency] };
    input.assignment.dependencies = [{ taskId: dependency.id, taskDigest: taskVersion(dependency) }];
    await check({ requests: [input] });
    await expect(
      check({ requests: [{ ...input, assignment: { ...input.assignment, dependencies: [] } }] }),
    ).rejects.toThrow('math_task_condition_version_invalid');
    expect(host.verify).toHaveBeenCalledOnce();
  });

  it('preserves current request snapshots while a verifier is running', async () => {
    host.verify.mockImplementationOnce(async input => {
      requests[0]!.assignment.seedCommit = 'caller-mutated-seed';
      return verified(input);
    });
    const [proof] = await check();
    expect(proof!.seedCommit).toBe(seedCommit);
    expect(proof!.changes.length).toBeGreaterThan(0);
    expect(isAttributedTaskProof(proof!)).toBe(true);
  });

  it('rejects verifier receipts bound to an unexpected commit', async () => {
    host.verify.mockImplementationOnce(async input => verified({ ...input, targetCommit: commit }));
    const [proof] = await check();
    expect(proof!.passed).toBe(false);
    expect(isAttributedTaskProof(proof!)).toBe(false);
    expect((await check())[0]!.passed).toBe(true);
    expect(host.verify).toHaveBeenCalledTimes(2);
  });

  it('permits another check after a verifier exception', async () => {
    host.verify.mockRejectedValueOnce(new Error('temporary verifier transport failure'));
    await expect(check()).rejects.toThrow('temporary verifier transport failure');
    expect((await check())[0]!.passed).toBe(true);
    expect(host.verify).toHaveBeenCalledTimes(2);
  });

  it('shares snapshot source reads and declaration indexes across target projections', () => {
    const sources = vi.spyOn(problemApi, 'committedSource');
    const declarations = vi.spyOn(leanSource, 'inspectLeanProjectionDeclarations');
    const projectSources = createTaskSourceProjector(problem, workspace, commit);
    const baseline = { sources: sources.mock.calls.length, declarations: declarations.mock.calls.length };
    expect(baseline.sources).toBe(problem.ownedFiles.length);
    expect(baseline.declarations).toBeGreaterThan(0);
    projectSources(tasks[0]!, []);
    projectSources(tasks[1]!, []);
    expect({ sources: sources.mock.calls.length, declarations: declarations.mock.calls.length }).toEqual(baseline);
  });

  it('returns independent maps and freezes problem/source inputs for the projector lifetime', () => {
    const original = structuredClone(problem);
    const projectSources = createTaskSourceProjector(problem, workspace, commit);
    const expected = projectSources(tasks[0]!, []);
    const changed = projectSources(tasks[0]!, []);
    changed.clear();
    changed.set('Submission.lean', 'caller-mutated-source');
    problem.ownedFiles = [...problem.ownedFiles, 'Missing.lean'];
    problem.targets = [];
    fs.writeFileSync(path.join(project, 'Submission.lean'), 'uncommitted source changes');
    expect(projectSources(tasks[0]!, [])).toEqual(expected);
    expect(projectSources(tasks[1]!, []).get('Submission.lean')).not.toContain('caller-mutated-source');
    expect(projectSources(tasks[0]!, []).has('Missing.lean')).toBe(false);
    problem = original;
  });
});
