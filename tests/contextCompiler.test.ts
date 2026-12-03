import { describe, expect, it } from 'vitest';
import fs from 'node:fs';
import path from 'node:path';
import {
  COMPACT_CONTEXT_SOURCE_BYTES,
  compileContextSections,
  compileTaskContext,
  DEFAULT_OPTIONAL_TASK_CONTEXT_BYTES,
  DEFAULT_TASK_CONTEXT_BYTES,
  frozenSourceContext,
  type TaskContextInput,
} from '../src/solver/contextCompiler';
import { buildResearchContext, finalizeResearchDispatch } from '../src/solver/modules/context';
import { cooperativeWorkContract } from '../src/solver/modules/contracts';
import {
  hasTaskAcceptance,
  markTaskAcceptance,
  markTaskReferences,
  parseCooperationPlan,
  taskVersion,
  type CooperativeAction,
  type CooperativeTask,
  type TaskRecord,
} from '../src/solver/tasks';
import type { SolverProblem } from '../src/solver/problem';
import type { SolverRunState } from '../src/solver/archive';
import type { TaskProof } from '../src/solver/cooperativeProof';
import type { DeliveryRecord } from '../src/solver/deliveries';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { buildProofContinuation } from '../src/solver/progress';
import { createCapacityExploration } from '../src/solver/capacityExploration';
import { localExample, leadWorker, peerWorker, solverState } from './helpers/solver';

const baseCommit = 'a'.repeat(40),
  proofCommit = 'b'.repeat(40);
const formal = 'namespace Original\nvariable (n : Nat)\ntheorem target (h : n > 0) : n > 0 := by sorry\nend Original';
const problem = {
  projectRelative: 'generated/p',
  ownedFiles: ['Submission.lean'],
  declarations: { 'Submission.lean': [{ name: 'target', header: 'target (h : n > 0) : n > 0' }] },
  sourceImports: { 'Submission.lean': ['Mathlib.Data.Nat.Basic'] },
  sourceStructure: { 'Submission.lean': 'frozen-context' },
  targets: [{ proofPath: 'Submission.lean', theoremName: 'Original.target', declarationHash: 'original-type' }],
  receiptDigest: 'problem-receipt',
  baseCommit,
  contract: {
    formalStatement: formal,
    informalStatement: 'Positive n remains positive.',
    assumptions: ['n is a natural number', 'n > 0'],
    statementHash: 'statement',
    leanStatementHash: 'lean-statement',
  },
} as unknown as SolverProblem;
const lemma = (id: string, dependsOn: readonly string[] = [], type = '∀ n : Nat, n = n'): CooperativeTask => ({
  id,
  kind: 'lemma',
  objective: `Prove ${id}`,
  theoremName: `Original.${id}`,
  type,
  proofPath: 'Submission.lean',
  revision: 0,
  dependsOn,
});
const node = (task: CooperativeTask): TaskRecord => ({ task, status: 'pending', attempts: 0 });
const assign = (task: CooperativeTask): Extract<CooperativeAction, { kind: 'task' }> => ({
  kind: 'task',
  task,
  assignment: { taskId: task.id, taskDigest: taskVersion(task), workerId: 'researcher', seedCommit: proofCommit },
});
const input = (tasks: readonly TaskRecord[], action?: CooperativeAction): TaskContextInput => ({
  problem,
  cooperation: { tasks: [...tasks] },
  action,
  instructions: 'Strict Lean proof rules.',
  taskText: 'Prove the original target.',
  frozenContexts: { 'Submission.lean': frozenSourceContext(problem, 'Submission.lean', formal) },
});
const checked = (task: CooperativeTask, conditions: TaskProof['conditions'] = []): TaskProof => ({
  commit: proofCommit,
  sourceDigest: 'checked-source',
  passed: true,
  seedCommit: baseCommit,
  taskDigest: taskVersion(task),
  conditions,
  changes: [{ file: 'Submission.lean', name: task.theoremName!, after: 'PRIVATE_PROOF_BODY' }],
  verification: {
    status: 'kernel_verified',
    targetCommit: proofCommit,
    results: [
      {
        receiptId: 'kernel-receipt',
        status: 'kernel_verified',
        targetCommit: proofCommit,
      },
    ],
  } as TaskProof['verification'],
});
const delivery = (task: CooperativeTask, id: string, summary = id): DeliveryRecord => ({
  id,
  taskId: task.id,
  taskDigest: taskVersion(task),
  kind: 'failure',
  status: 'failed',
  groupId: task.groupId,
  producer: 'peer',
  statement: '',
  premises: [],
  dependencies: [],
  remainingObligations: [],
  summary,
  evidenceRefs: [],
  createdAt: 1,
});
const researchInputs = (message: string) =>
  JSON.parse(
    message
      .split(
        'Research inputs for this planning decision (advisory, not checked lemmas or proof acceptance; retrieve a long finding from savedSource commit and notesPath):\n',
      )[1]
      .split('\n')[0],
  );

it('keeps a current reverse feasibility refutation mandatory for Lead with no optional context', () => {
  const core = lemma('core'),
    goal: CooperativeTask = {
      id: 'goal',
      kind: 'goal',
      objective: 'Original target',
      revision: 0,
      dependsOn: ['core'],
      proofPath: 'Submission.lean',
      theoremName: 'Original.target',
    };
  const review: CooperativeTask = {
    id: 'feasibility',
    kind: 'research',
    objective: 'Challenge the core',
    revision: 0,
    dependsOn: ['goal', 'core'],
    reviewScope: 'feasibility',
  };
  const finding = JSON.stringify({
    taskId: review.id,
    conclusion: 'refuted',
    needsDecision: true,
    summary: 'COUNTEREXAMPLE_SENTINEL',
    evidenceRefs: ['FIXED_COUNTEREXAMPLE_REF'],
  });
  const tasks = [node(core), node(goal), { ...node(review), status: 'completed' as const, finding }];
  const cooperation = {
    tasks,
    deliveries: [
      {
        ...delivery(review, 'refutation', 'COUNTEREXAMPLE_SENTINEL'),
        kind: 'research' as const,
        status: 'advisory' as const,
        findingDigest: mathDigest(finding),
        commit: proofCommit,
        evidenceRefs: ['FIXED_COUNTEREXAMPLE_REF'],
        dependencies: [goal, core].map(task => ({ taskId: task.id, taskDigest: taskVersion(task) })),
      },
    ],
  };
  const context = compileTaskContext({
    ...input(tasks, { kind: 'lead', seedCommit: baseCommit }),
    cooperation,
    maxOptionalContextBytes: 0,
  });
  expect(context.manifest.included).toContainEqual(
    expect.objectContaining({ id: 'lead-research-inputs', required: true }),
  );
  expect(context.manifest.requiredTaskIds).toContain(review.id);
  expect(researchInputs(context.message).inputs).toEqual([
    expect.objectContaining({
      deliveryId: 'refutation',
      finding,
      evidenceRefs: ['FIXED_COUNTEREXAMPLE_REF'],
      savedSource: { commit: proofCommit, notesPath: 'RESEARCH.md' },
    }),
  ]);
  // A revised source task makes the refutation historical; it is no longer a current planning input.
  const revised = [
    node(core),
    node(goal),
    { ...node({ ...review, revision: 1 }), status: 'completed' as const, finding },
  ];
  const late = compileTaskContext({
    ...input(revised, { kind: 'lead', seedCommit: baseCommit }),
    cooperation: { ...cooperation, tasks: revised },
    maxOptionalContextBytes: 0,
  });
  expect(late.manifest.included.some(item => item.id === 'lead-research-inputs')).toBe(false);
});

it('bounds many refutations newest first without expanding the backlog into the mandatory prompt', () => {
  const review: CooperativeTask = {
    id: 'feasibility',
    kind: 'research',
    objective: 'Challenge the core',
    revision: 0,
    dependsOn: [],
  };
  const finding = JSON.stringify({ conclusion: 'refuted', summary: 'A boundary witness.' });
  const tasks = [{ ...node(review), status: 'completed' as const, finding }];
  const cooperation = {
    tasks,
    deliveries: Array.from({ length: 1000 }, (_, index) => ({
      ...delivery(review, `challenge_${index}`),
      kind: 'research' as const,
      status: 'advisory' as const,
      findingDigest: mathDigest(finding),
      commit: proofCommit,
    })),
  };
  const before = structuredClone(cooperation);
  const context = compileTaskContext({
    ...input(tasks, { kind: 'lead', seedCommit: baseCommit }),
    cooperation,
    maxOptionalContextBytes: 0,
    maxContextBytes: 32 * 1024,
  });
  const shown = researchInputs(context.message);
  expect(shown.inputs.map((item: any) => item.deliveryId)).toEqual(
    Array.from({ length: 8 }, (_, index) => `challenge_${999 - index}`),
  );
  expect(shown.unshown).toBe(992);
  expect(context.manifest.mandatoryBytes).toBeLessThan(32 * 1024);
  expect(cooperation).toEqual(before);
});

it('references a long finding by digest instead of inlining it', () => {
  const review: CooperativeTask = {
    id: 'feasibility',
    kind: 'research',
    objective: 'Challenge the core',
    revision: 0,
    dependsOn: [],
  };
  const finding = JSON.stringify({ conclusion: 'refuted', summary: 'LONG_WITNESS '.repeat(1000) });
  const tasks = [{ ...node(review), status: 'completed' as const, finding }];
  const cooperation = {
    tasks,
    deliveries: [
      {
        ...delivery(review, 'long'),
        kind: 'research' as const,
        status: 'advisory' as const,
        findingDigest: mathDigest(finding),
        commit: proofCommit,
      },
    ],
  };
  const context = compileTaskContext({
    ...input(tasks, { kind: 'lead', seedCommit: baseCommit }),
    cooperation,
    maxOptionalContextBytes: 0,
  });
  expect(researchInputs(context.message).inputs).toEqual([
    expect.objectContaining({
      deliveryId: 'long',
      findingBytes: Buffer.byteLength(finding),
      findingDigest: mathDigest(finding),
    }),
  ]);
  expect(context.message).not.toContain('LONG_WITNESS '.repeat(1000));
});

it('dispatches the full frozen problem and exact dependency interfaces even when resuming from feedback', () => {
  const exactType = '∀ (n : Nat), ' + 'n = n ∧ '.repeat(3000) + 'True';
  const root = lemma('root', ['bridge']),
    bridge = lemma('bridge', ['base'], exactType),
    base = lemma('base');
  const state = {
    environmentDigest: 'environment',
    cooperation: { tasks: [node(root), node(bridge), node(base)] },
  } as SolverRunState;
  const context = buildResearchContext(problem, state, {
    root: '/runtime',
    worktree: '/proof',
    environment: {},
    taskText: 'Original task instructions.',
    retrievalRoot: '/library',
    sourceFeedback: 'Repair the current consumer.',
    assignment: assign(root),
    frozenContexts: input([]).frozenContexts,
  });
  expect(context.message).toContain(formal);
  expect(context.message).toContain('n is a natural number');
  expect(context.message).toContain(JSON.stringify(exactType));
  expect(context.message).toContain('Mathlib.Data.Nat.Basic');
  expect(context.message).toContain('generated/p/Submission.lean');
  expect(context.message).toContain(baseCommit);
  expect(context.message).toContain(taskVersion(bridge));
  expect(context.manifest?.requiredTaskIds).toEqual(['root', 'bridge', 'base']);
  expect(context.manifest?.included.find(item => item.id === 'task-interfaces')?.required).toBe(true);
  expect(context.manifest?.evidence).toBe('recorded-not-replayed');
});

it('rejects a missing direct prerequisite and a changed assignment before model dispatch', () => {
  const task = lemma('consumer', ['absent']);
  expect(() => compileTaskContext(input([node(task)], assign(task)))).toThrow(
    'math_context_missing_required:dependency:absent',
  );
  const action = assign(task);
  action.assignment.taskDigest = 'old-version';
  expect(() => compileTaskContext(input([node(task)], action))).toThrow(
    'math_context_stale_required:assignment:consumer',
  );
});

it('retains complete current host and assigned-task failures with no optional allowance', () => {
  const task = lemma('current'),
    peer = lemma('peer');
  const feedback = 'Repair the failed source check.\n' + 'Lean diagnostic context.\n'.repeat(700) + 'EXACT_FINAL_GOAL';
  const context = compileTaskContext({
    ...input(
      [
        { ...node(task), feedback },
        { ...node(peer), feedback: 'UNRELATED_PEER_FAILURE' },
      ],
      assign(task),
    ),
    feedback: 'CURRENT_HOST_FAILURE',
    maxOptionalContextBytes: 0,
  });
  expect(context.message).toContain(feedback);
  expect(context.message).toContain('CURRENT_HOST_FAILURE');
  expect(context.message).not.toContain('UNRELATED_PEER_FAILURE');
  expect(context.manifest.included).toEqual(
    expect.arrayContaining([
      expect.objectContaining({ id: 'feedback:current', kind: 'feedback', required: true }),
      expect.objectContaining({ id: 'current-feedback', kind: 'feedback', required: true }),
    ]),
  );
  expect(context.manifest.included.filter(item => item.id === 'feedback:current')).toHaveLength(1);
  expect(context.manifest.omitted).toContainEqual({ id: 'feedback:peer', kind: 'feedback', reason: 'optional-budget' });
  expect(context.manifest.optionalBytes).toBe(0);
});

it('retains current original-problem feedback without a cooperative assignment', () => {
  const context = compileTaskContext({ ...input([]), feedback: 'S3_CURRENT_FAILURE', maxOptionalContextBytes: 0 });
  expect(context.message).toContain('S3_CURRENT_FAILURE');
  expect(context.manifest.included).toContainEqual(expect.objectContaining({ id: 'current-feedback', required: true }));
});

it.each([1, 1000])(
  'shows a bounded search hint for %i repeated local failures without authorizing cached verification',
  count => {
    const task = lemma('current'),
      source = input([node(task)], assign(task));
    const failure = {
      id: 'new-failure',
      taskId: task.id,
      taskDigest: taskVersion(task),
      inputDigest: 'mathematical-inputs',
      basis: { contractDigest: 'contract', environmentDigest: 'environment', dependencies: {} },
      attemptFingerprint: 'same-local-attempt',
      relatedFailureIds: ['old-failure'],
      sourceDigest: 'changed-full-source',
      targetDigest: 'moved-target',
      seedSourceDigest: 'seed',
      seedTargetDigest: 'seed-target',
      canonicalSourceDigest: 'canonical',
      canonicalTargetDigest: 'canonical-target',
      feedback: 'Existing diagnostic.',
    };
    source.cooperation!.failedTaskInputs = Array.from({ length: count }, (_, index) => ({
      ...failure,
      id: `failure-${index}`,
      attemptFingerprint: `same-local-attempt-${index}`,
    }));
    const context = compileTaskContext({ ...source, maxContextBytes: 16 * 1024, maxOptionalContextBytes: 0 });
    expect(context.manifest.included).toContainEqual(
      expect.objectContaining({ id: 'repeated-attempts', required: true }),
    );
    expect(context.message).toContain('same-local-attempt');
    expect(context.message).toContain('not mathematical equivalence or permission to reuse a verification result');
    expect(context.message).toContain(`"relatedAttemptFingerprints":${count}`);
    expect(context.manifest.omitted.filter(item => item.id === 'repeated-attempt-history')).toHaveLength(
      count > 1 ? 1 : 0,
    );
    expect(source.cooperation!.failedTaskInputs).toHaveLength(count);
    expect(source.cooperation!.tasks[0].status).toBe('pending');
  },
);

it('reports mandatory overflow instead of silently discarding the current failed goal', () => {
  const task = lemma('current');
  expect(() =>
    compileTaskContext({
      ...input([{ ...node(task), feedback: 'EXACT_FAILURE'.repeat(10000) }], assign(task)),
      maxContextBytes: 12000,
      maxOptionalContextBytes: 0,
    }),
  ).toThrow('math_context_mandatory_overflow:');
});

it('keeps a rejected planning decision mandatory when optional context does not fit', () => {
  const action = { kind: 'lead' as const, seedCommit: baseCommit };
  const cooperation = {
    tasks: [],
    error: 'math_plan_invalid_proof_target: task k0, field theoremName',
    planRejection: { proposalDigest: 'proposal', inputDigest: 'inputs', error: 'invalid', stalled: false },
  };
  const context = compileTaskContext({
    ...input([], action),
    cooperation,
    maxContextBytes: 6000,
    optional: [{ id: 'oversized-hint', kind: 'feedback', text: 'OPTIONAL_HINT '.repeat(10000) }],
  });
  expect(context.message).toContain(cooperation.error);
  expect(context.message).toContain('Original.target');
  expect(context.manifest.included.find(item => item.id === 'plan-rejection')?.required).toBe(true);
  expect(context.manifest.omitted).toContainEqual({ id: 'oversized-hint', kind: 'feedback', reason: 'budget' });
});

it('keeps exact unresolved research proposals mandatory after optional delivery selection and budget limits', () => {
  const research: CooperativeTask = {
    id: 'investigate',
    kind: 'research',
    objective: 'Find a bridge',
    dependsOn: [],
    revision: 0,
  };
  const tasks = [{ ...node(research), status: 'completed' as const }];
  const proposal = lemma('proposed_bridge', [], '∀ n : Nat, n + 0 = n');
  const proposalDelivery: DeliveryRecord = {
    ...delivery(research, 'proposal'),
    kind: 'research',
    status: 'advisory',
    lemmaRequests: [proposal],
    commit: proofCommit,
  };
  const cooperation = {
    tasks,
    deliveries: [
      proposalDelivery,
      ...Array.from({ length: 9 }, (_, index) => ({
        ...delivery(research, `later-${index}`),
        producer: `other-${index}`,
      })),
    ],
  };
  const context = compileTaskContext({
    ...input(tasks, { kind: 'lead', seedCommit: baseCommit }),
    cooperation,
    maxOptionalContextBytes: 0,
  });
  expect(context.manifest.included).toContainEqual(
    expect.objectContaining({ id: 'lead-research-inputs', required: true }),
  );
  expect(context.manifest.omitted).toContainEqual({
    id: 'delivery:proposal',
    kind: 'delivery',
    reason: 'selection-limit',
  });
  expect(context.message).toContain(JSON.stringify(proposal.type));
  expect(researchInputs(context.message).inputs).toEqual([
    expect.objectContaining({
      deliveryId: 'proposal',
      lemmaRequests: [proposal],
      savedSource: { commit: proofCommit, notesPath: 'RESEARCH.md' },
    }),
  ]);
});

it('stops presenting a proposal once the Lead adopts its id', () => {
  const research: CooperativeTask = {
    id: 'investigate',
    kind: 'research',
    objective: 'Find a bridge',
    dependsOn: [],
    revision: 0,
  };
  const proposal = lemma('adopted_proposal'),
    tasks = [{ ...node(research), status: 'completed' as const }, node(proposal)];
  const context = compileTaskContext({
    ...input(tasks, { kind: 'lead', seedCommit: baseCommit }),
    cooperation: {
      tasks,
      deliveries: [
        { ...delivery(research, 'adopted'), kind: 'research', status: 'advisory', lemmaRequests: [proposal] },
      ],
    },
    maxOptionalContextBytes: 0,
  });
  expect(context.manifest.included.some(item => item.id === 'lead-research-inputs')).toBe(false);
});

it('keeps a thousand proposals from one delivery bounded with zero optional allowance', () => {
  const research: CooperativeTask = {
    id: 'investigate',
    kind: 'research',
    objective: 'Find exact bridges',
    dependsOn: [],
    revision: 0,
  };
  const tasks = [{ ...node(research), status: 'completed' as const }];
  const proposals = Array.from({ length: 1000 }, (_, index) => lemma(`proposal_${index}`, [], 'True'));
  const cooperation = {
    tasks,
    deliveries: [
      {
        ...delivery(research, 'many-proposals'),
        kind: 'research' as const,
        status: 'advisory' as const,
        lemmaRequests: proposals,
        commit: proofCommit,
      },
    ],
  };
  const before = structuredClone(cooperation);
  const context = compileTaskContext({
    ...input(tasks, { kind: 'lead', seedCommit: baseCommit }),
    cooperation,
    maxOptionalContextBytes: 0,
  });
  const [shown] = researchInputs(context.message).inputs;
  expect(shown.lemmaRequests).toEqual(proposals.slice(0, 8));
  expect(shown.unshownProposals).toBe(992);
  expect(context.manifest.mandatoryBytes).toBeLessThan(32 * 1024);
  expect(context.message).not.toContain(proposals[999].theoremName);
  expect(cooperation).toEqual(before);
});

it('dispatches one explicit work contract while retaining exact proof inputs and host acceptance', () => {
  const task = lemma('typed_bridge'),
    state = { environmentDigest: 'environment', cooperation: { tasks: [node(task)] } } as SolverRunState;
  const context = buildResearchContext(problem, state, {
    root: '/runtime',
    worktree: '/proof',
    environment: {},
    taskText: 'Prove the original target',
    retrievalRoot: '/library',
    assignment: assign(task),
    frozenContexts: input([]).frozenContexts,
  });
  expect(context.workContract).toMatchObject({
    stage: 'formal-proof',
    owner: 'proof-worker',
    output: 'saved-exact-typed-declaration',
    consumer: 'M2-then-canonical-integration',
    acceptance: 'independent-exact-source-check',
    input: { taskId: task.id, taskDigest: taskVersion(task) },
  });
  expect(context.manifest?.included).toContainEqual(expect.objectContaining({ id: 'work-contract', required: true }));
  expect(context.message).toContain(JSON.stringify(task.type));
  expect(cooperativeWorkContract({ kind: 'assemble', seedCommit: proofCommit }, [node(task)])).toMatchObject({
    stage: 'integration',
    owner: 'host',
    output: 'fixed-original-proof-check',
    sourcePolicy: 'read-only',
    acceptance: 'independent-exact-source-check',
    input: { seedCommit: proofCommit },
  });
});

it('keeps executable parallel-work guidance mandatory for Lead decisions', () => {
  const state = { environmentDigest: 'environment', cooperation: { tasks: [node(lemma('bridge'))] } } as SolverRunState;
  const context = buildResearchContext(problem, state, {
    root: '/runtime',
    worktree: '/proof',
    environment: {},
    taskText: 'Prove the original target',
    retrievalRoot: '/library',
    assignment: { kind: 'lead', seedCommit: baseCommit, planVersion: 'v1', planNonce: 'dispatch' },
    frozenContexts: input([]).frozenContexts,
    maxOptionalContextBytes: 0,
  });
  expect(context.workContract).toMatchObject({
    stage: 'route-planning',
    output: 'validated-task-graph',
    acceptance: 'host-plan-validation',
  });
  expect(context.workContract).not.toHaveProperty('deliveryGuidance');
  expect(context.instructions).toContain('Delegate unresolved library or mathematical searches as research tasks');
  expect(context.continuationMessage).not.toContain(
    'Delegate unresolved library or mathematical searches as research tasks',
  );
  expect(context.message).toContain(JSON.stringify(context.workContract));
  expect(context.continuationMessage).toContain(JSON.stringify(context.workContract));
  expect(context.manifest).toMatchObject({ maxOptionalBytes: 0, optionalBytes: 0 });
  expect(context.manifest!.included).toContainEqual(expect.objectContaining({ id: 'work-contract', required: true }));
});

it.each(['research', 'sketch', 'capacity-exploration'] as const)(
  'keeps prompt typed-proposal handoff available to %s without granting proof acceptance or source access',
  kind => {
    const target = node(lemma('target'));
    const question: CooperativeTask = {
      id: 'question',
      kind: kind === 'sketch' ? 'sketch' : 'research',
      objective: 'Find the smallest useful typed step and its application',
      dependsOn: [],
      revision: 0,
    };
    const assigned =
      kind === 'capacity-exploration'
        ? createCapacityExploration(
            target,
            { id: 'researcher' },
            [target],
            { environmentDigest: 'environment', problemReceiptDigest: problem.receiptDigest },
            'interface',
          )
        : node(question);
    const tasks = kind === 'capacity-exploration' ? [target, assigned] : [assigned];
    const state = { environmentDigest: 'environment', cooperation: { tasks } } as SolverRunState;
    const context = buildResearchContext(problem, state, {
      root: '/runtime',
      worktree: '/proof',
      environment: {},
      taskText: 'Prove the original target',
      retrievalRoot: '/library',
      assignment: assign(assigned.task),
      frozenContexts: input([]).frozenContexts,
      maxOptionalContextBytes: 0,
    });
    expect(context.workContract).toMatchObject({
      stage: kind === 'capacity-exploration' ? kind : 'investigation',
      acceptance: 'advisory-only',
      sourcePolicy: 'read-only',
    });
    expect(context.workContract).not.toHaveProperty('deliveryGuidance');
    expect(context.instructions).toContain('lemmaRequests');
    expect(context.continuationMessage).not.toContain('For a substantive finding or unresolved gap');
    expect(context.message).toContain(JSON.stringify(context.workContract));
    expect(context.continuationMessage).toContain(JSON.stringify(context.workContract));
    expect(context.manifest).toMatchObject({ maxOptionalBytes: 0, optionalBytes: 0 });
    expect(context.manifest!.included).toContainEqual(expect.objectContaining({ id: 'work-contract', required: true }));
    expect(assigned).toMatchObject({ status: 'pending', attempts: 0 });
    expect(assigned).not.toHaveProperty('proof');
  },
);

it('keeps a goal worker on its assigned proof when unrelated seed goals are unfinished', () => {
  const task: CooperativeTask = {
    id: 'goal',
    kind: 'goal',
    objective: 'Prove the original target',
    proofPath: 'Submission.lean',
    theoremName: 'Original.target',
    dependsOn: [],
    revision: 0,
  };
  const state = { environmentDigest: 'environment', cooperation: { tasks: [node(task)] } } as SolverRunState;
  const context = buildResearchContext(problem, state, {
    root: '/runtime',
    worktree: '/proof',
    environment: {},
    taskText: 'Prove the original target',
    retrievalRoot: '/library',
    assignment: assign(task),
    frozenContexts: input([]).frozenContexts,
  });
  expect(context.instructions).toContain('Prove only the original declaration named in the current assignment.');
  expect(context.instructions).toContain('including existing sorry placeholders');
  expect(context.instructions).toContain('do not prove or rewrite them to make the whole file pass');
  expect(context.instructions).toContain('checks the full candidate after integration');
  expect(context.instructions).not.toContain(
    'Check the complete saved target file and its local imports before delivery',
  );
});

it('rejects mismatched mandatory dependency and proof evidence versions', () => {
  const prerequisite = lemma('prerequisite'),
    consumer = lemma('consumer', [prerequisite.id]),
    action = assign(consumer);
  action.assignment.dependencies = [{ taskId: prerequisite.id, taskDigest: 'old-version' }];
  expect(() => compileTaskContext(input([node(consumer), node(prerequisite)], action))).toThrow(
    'math_context_stale_required:dependency:prerequisite',
  );
  const proof = { ...checked(prerequisite), taskDigest: 'old-version' };
  expect(() =>
    compileTaskContext(
      input(
        [node(consumer), { ...node(prerequisite), status: 'integrated', integratedCheck: proof }],
        assign(consumer),
      ),
    ),
  ).toThrow('math_context_stale_required:evidence:prerequisite');
});

it('retains the parked original-goal frontier and its reopening conditions when advisory notes do not fit', () => {
  const core = node(lemma('core'));
  core.status = 'blocked';
  core.routeParking = ['core-blocker'];
  core.feedback = 'The assigned analytic declaration is missing.';
  const goal = node({ ...lemma('goal', ['core']), kind: 'goal', theoremName: 'Original.target' });
  const blocker = {
    id: 'core-blocker',
    taskId: 'core',
    groupId: 'main',
    taskDigest: taskVersion(core.task),
    mechanism: 'No uniform critical-line cancellation estimate.',
    scope: 'The combined-conductor inference.',
    status: 'parked',
    evidenceStatus: 'advisory',
    reopenOn: [{ kind: 'contract-changed' }],
    basis: { secret: 'PRIVATE_RECURRENCE_BASIS' },
  };
  const context = compileTaskContext({
    ...input([core, goal], { kind: 'lead', seedCommit: baseCommit }),
    cooperation: { tasks: [core, goal], blockers: [blocker] } as TaskContextInput['cooperation'],
    maxContextBytes: 8000,
    optional: [{ id: 'long-research-note', kind: 'finding', text: 'OPTIONAL_NOTE '.repeat(2000) }],
  });
  expect(context.manifest.included).toContainEqual(
    expect.objectContaining({ id: 'original-goal-frontier', required: true }),
  );
  expect(context.message).toContain(blocker.mechanism);
  expect(context.message).toContain('contract-changed');
  expect(context.message).toContain(core.feedback);
  expect(context.message).not.toContain('PRIVATE_RECURRENCE_BASIS');
  expect(context.manifest.omitted).toContainEqual({ id: 'long-research-note', kind: 'finding', reason: 'budget' });
});

it('omits stale and unrelated blockers from the mandatory original-goal frontier', () => {
  const core = node(lemma('core'));
  core.status = 'blocked';
  const goal = node({ ...lemma('goal', ['core']), kind: 'goal', theoremName: 'Original.target' });
  const blocker = {
    id: 'old',
    taskId: core.task.id,
    groupId: 'main',
    taskDigest: 'old-version',
    mechanism: 'STALE_BLOCKER',
    scope: 'stale inference',
    status: 'parked',
  };
  const hidden = { ...blocker, id: 'unrelated', taskId: 'absent', mechanism: 'UNRELATED_PRIVATE_BLOCKER' };
  const context = compileTaskContext({
    ...input([core, goal], { kind: 'lead', seedCommit: baseCommit }),
    cooperation: { tasks: [core, goal], blockers: [blocker, hidden] } as TaskContextInput['cooperation'],
  });
  expect(context.message).not.toContain('STALE_BLOCKER');
  expect(context.message).not.toContain('UNRELATED_PRIVATE_BLOCKER');
});

it('keeps goal-owned OR-route blockers mandatory when the frontier consists of route prerequisites', () => {
  const a = node(lemma('a')),
    b = node(lemma('b'));
  const closeA = node(lemma('close_a', ['a'])),
    closeB = node(lemma('close_b', ['b']));
  const goal = node({ ...lemma('goal'), kind: 'goal', theoremName: 'Original.target' });
  const routes = [
    { id: 'route_a', targetTaskId: 'goal', prerequisiteTaskIds: ['a'], closingTaskId: 'close_a' },
    { id: 'route_b', targetTaskId: 'goal', prerequisiteTaskIds: ['b'], closingTaskId: 'close_b' },
  ];
  goal.alternativeRoutes = routes;
  goal.parkedRoutes = { route_a: ['route-a-blocker'], route_b: ['route-b-blocker'] };
  const blockers = routes.map(route => ({
    id: `${route.id}-blocker`,
    taskId: 'goal',
    groupId: 'main',
    routeId: route.id,
    taskDigest: taskVersion(goal.task),
    mechanism: `Missing local input for ${route.id}.`,
    scope: 'Route closing inference.',
    status: 'parked',
    evidenceStatus: 'advisory',
    reopenOn: [{ kind: 'contract-changed' }],
  }));
  const tasks = [goal, a, b, closeA, closeB];
  const context = compileTaskContext({
    ...input(tasks, { kind: 'lead', seedCommit: baseCommit }),
    cooperation: { tasks, proofRoutes: routes, blockers } as TaskContextInput['cooperation'],
    maxContextBytes: 11000,
    optional: [{ id: 'long-note', kind: 'finding', text: 'OPTIONAL_OR_ROUTE_NOTE '.repeat(2000) }],
  });
  const mandatory = context.message.split('Unfinished original goals and their current frontier')[1].split('\n\n')[0];
  for (const blocker of blockers) expect(mandatory).toContain(blocker.mechanism);
  expect(mandatory).toContain('contract-changed');
  expect(context.manifest.included).toContainEqual(
    expect.objectContaining({ id: 'original-goal-frontier', required: true }),
  );
  expect(context.manifest.omitted).toContainEqual({ id: 'long-note', kind: 'finding', reason: 'budget' });
});

it('fails explicitly when mandatory Unicode mathematics exceeds the byte allowance', () => {
  const task = lemma('large', [], '∀ n : ℕ, ' + 'n ∈ ℕ ∧ '.repeat(3000) + 'True');
  expect(() => compileTaskContext({ ...input([node(task)], assign(task)), maxContextBytes: 5000 })).toThrow(
    'math_context_mandatory_overflow',
  );
});

it('omits oversized optional notes with a manifest while preserving the complete mandatory interface', () => {
  const task = lemma('consumer');
  const context = compileTaskContext({
    ...input([{ ...node(task), finding: 'TOO_LARGE_OPTIONAL_NOTE '.repeat(1000) }], assign(task)),
    instructions: 'Rules in Chinese: 严格检查。',
    maxContextBytes: 8500,
  });
  expect(context.message).toContain(JSON.stringify(task.type));
  expect(context.message).not.toContain('TOO_LARGE_OPTIONAL_NOTE');
  expect(context.manifest.omitted).toContainEqual({ id: 'finding:consumer', kind: 'finding', reason: 'budget' });
  expect(context.manifest.usedBytes).toBe(
    Buffer.byteLength(context.message) + Buffer.byteLength('Rules in Chinese: 严格检查。'),
  );
  expect(context.manifest.usedBytes).toBeLessThanOrEqual(8500);
  expect(context.manifest.mandatoryBytes).toBeLessThanOrEqual(context.manifest.usedBytes);
});

it('prefers failures on this task and its dependencies over unrelated deliveries', () => {
  const prerequisite = lemma('prerequisite'),
    task = lemma('consumer', [prerequisite.id]);
  const others = Array.from({ length: 10 }, (_, index) => lemma(`other${index}`));
  const records = [
    delivery(task, 'own-failure'),
    delivery(prerequisite, 'dependency-failure'),
    ...others.map(item => delivery(item, `unrelated-${item.id}`)),
  ];
  const context = compileTaskContext({
    ...input([node(task), node(prerequisite), ...others.map(node)], assign(task)),
    cooperation: { tasks: [node(task), node(prerequisite), ...others.map(node)], deliveries: records },
  });
  expect(
    context.manifest.included
      .filter(item => item.kind === 'delivery')
      .slice(0, 2)
      .map(item => item.id),
  ).toEqual(['delivery:own-failure', 'delivery:dependency-failure']);
  expect(context.manifest.omitted.filter(item => item.reason === 'selection-limit')).toHaveLength(4);
});

it('accounts for stale, superseded and repeated optional deliveries explicitly', () => {
  const task = lemma('task'),
    stale = { ...delivery(task, 'stale'), taskDigest: 'stale' };
  const superseded = { ...delivery(task, 'superseded'), status: 'superseded' as const };
  const context = compileTaskContext({
    ...input([node(task)], assign(task)),
    cooperation: { tasks: [node(task)], deliveries: [delivery(task, 'old'), stale, superseded, delivery(task, 'new')] },
  });
  expect(context.manifest.omitted).toEqual(
    expect.arrayContaining([
      { id: 'delivery:old', kind: 'delivery', reason: 'duplicate' },
      { id: 'delivery:stale', kind: 'delivery', reason: 'stale-version' },
      { id: 'delivery:superseded', kind: 'delivery', reason: 'superseded' },
    ]),
  );
  expect(context.manifest.included.some(item => item.id === 'delivery:new')).toBe(true);
});

it('keeps exact mathematical contracts larger than the separate optional allowance', () => {
  const task = lemma('large_contract', [], '∀ n : Nat, ' + 'n = n ∧ '.repeat(10000) + 'True');
  const context = compileTaskContext({
    ...input([node(task)], assign(task)),
    maxOptionalContextBytes: 0,
    optional: [{ id: 'unneeded-hint', kind: 'finding', text: 'OPTIONAL_UNNEEDED_HINT' }],
  });
  expect(context.message).toContain(JSON.stringify(task.type));
  expect(context.manifest.mandatoryBytes).toBeGreaterThan(DEFAULT_OPTIONAL_TASK_CONTEXT_BYTES);
  expect(context.manifest.maxBytes).toBe(DEFAULT_TASK_CONTEXT_BYTES);
  expect(context.manifest.optionalBytes).toBe(0);
  expect(context.manifest.omitted).toContainEqual({ id: 'unneeded-hint', kind: 'finding', reason: 'optional-budget' });
});

it('does not fill the hard context budget with optional history and records why each hint was skipped', () => {
  const task = lemma('consumer'),
    context = compileTaskContext({
      ...input([node(task)], assign(task)),
      optional: Array.from({ length: 10 }, (_, i) => ({
        id: `hint-${i}`,
        kind: 'history' as const,
        text: `HINT_${i}\n` + 'advisory detail '.repeat(1000),
      })),
    });
  expect(context.manifest.maxOptionalBytes).toBe(DEFAULT_OPTIONAL_TASK_CONTEXT_BYTES);
  expect(context.manifest.optionalBytes).toBeGreaterThan(0);
  expect(context.manifest.optionalBytes).toBeLessThanOrEqual(DEFAULT_OPTIONAL_TASK_CONTEXT_BYTES);
  expect(context.manifest.usedBytes).toBeLessThan(DEFAULT_TASK_CONTEXT_BYTES / 2);
  const included = new Set(context.manifest.included.map(item => item.id));
  for (let i = 0; i < 10; i++)
    if (!included.has(`hint-${i}`))
      expect(context.manifest.omitted).toContainEqual({ id: `hint-${i}`, kind: 'history', reason: 'optional-budget' });
  expect(context.manifest.usedBytes).toBe(
    Buffer.byteLength(context.message) + Buffer.byteLength(input([]).instructions),
  );
});

it.each([17, 32, 1000])(
  'keeps a full %i-item omission manifest with a bounded and verifiable inline preview',
  count => {
    const task = lemma('consumer');
    const context = compileTaskContext({
      ...input([node(task)], assign(task)),
      maxOptionalContextBytes: 0,
      optional: Array.from({ length: count }, (_, index) => ({
        id: `hint-${index}`,
        kind: 'history' as const,
        text: 'Advisory history.',
      })),
    });
    const inline = JSON.parse(context.message.split('Context compilation manifest:\n')[1]);
    expect(context.manifest.omitted).toHaveLength(count);
    expect(inline.omitted).toEqual(context.manifest.omitted.slice(0, 16));
    expect(inline.omissionSet).toMatchObject({
      selection: 'bounded-preview',
      count,
      digest: mathDigest(canonicalMathJson(context.manifest.omitted)),
      reference: { path: 'CONTEXT-MANIFEST.json', field: 'omitted' },
    });
    expect(context.manifest.usedBytes).toBe(
      Buffer.byteLength(context.message) + Buffer.byteLength(input([]).instructions),
    );
    expect(context.manifest.mandatoryBytes).toBeLessThan(8 * 1024);
  },
);

it.each([-1, NaN, Infinity, 1.5])('rejects invalid optional byte allowance %s', maxOptionalContextBytes => {
  expect(() => compileTaskContext({ ...input([]), maxOptionalContextBytes })).toThrow(
    'math_context_invalid_budget:maxOptionalContextBytes',
  );
});

it('enforces both UTF-8 budgets without embedding the context manifest', () => {
  const instructions = 'Solve.';
  const required = { id: 'original', kind: 'problem', text: '∀' } as const;
  const hints = [
    { id: 'large', kind: 'finding', text: '∀'.repeat(5) },
    { id: 'fits', kind: 'finding', text: 'α' },
    { id: 'extra', kind: 'finding', text: 'β' },
  ] as const;
  const compiled = compileContextSections({
    instructions,
    mandatory: [required],
    optional: hints,
    maxContextBytes: 17,
    maxOptionalContextBytes: 4,
    inlineManifest: false,
  });
  expect(compiled.message).toBe('∀\n\nα');
  expect(compiled.manifest).toMatchObject({
    usedBytes: 13,
    mandatoryBytes: 9,
    optionalBytes: 4,
    omitted: [
      { id: 'large', reason: 'budget' },
      { id: 'extra', reason: 'optional-budget' },
    ],
  });
});

it('projects advisory deliveries into recoverable references without duplicating proof inventories or artifact headers', () => {
  const task = lemma('consumer'),
    proof = referenceProof(task),
    proposed = lemma('proposed_helper', [], '∀ n : Nat, n + 0 = n');
  const record: DeliveryRecord = {
    ...delivery(task, 'recoverable'),
    kind: 'proof',
    status: 'verified',
    commit: proofCommit,
    sourceDigest: proof.sourceDigest,
    actualReferences: proof.references,
    evidence: {
      passed: true,
      verification: {
        status: 'kernel_verified',
        targetCommit: proofCommit,
        results: [{ receiptId: 'DUPLICATE_DELIVERY_RECEIPT' }],
      },
    },
    summary: 'The helper is available for the consumer.',
    remainingObligations: ['The original target remains open.'],
    lemmaRequests: [proposed],
    artifacts: {
      schema: 'theorem-os.delivery-artifacts.v1',
      scope: 'advisory-unverified',
      problemReceiptDigest: problem.receiptDigest,
      taskId: task.id,
      taskDigest: taskVersion(task),
      seedCommit: baseCommit,
      commit: proofCommit,
      artifacts: [
        {
          id: 'artifact-id',
          kind: 'owned-source',
          file: 'generated/p/Submission.lean',
          proofPath: 'Submission.lean',
          fileSha256: 'file-hash',
          sha256: 'code-hash',
          bytes: 120000,
          declarations: [
            {
              name: 'Original.consumer',
              header: 'LOCAL_ONLY_ARTIFACT_HEADER '.repeat(5000),
              sha256: 'declaration-hash',
              draft: false,
            },
          ],
        },
      ],
    },
  };
  Object.assign(record, { diagnostics: { stdoutPreview: 'LOCAL_ONLY_DIAGNOSTICS' } });
  const original = structuredClone(record),
    context = compileTaskContext({
      ...input([], assign(task)),
      cooperation: { tasks: [{ ...node(task), status: 'integrated', integratedCheck: proof }], deliveries: [record] },
    });
  const visible = contextLine(
    context.message,
    'Current-version delivery selected for this task (advisory; retain unproved obligations):',
  );
  expect(visible.savedSource).toEqual({
    commit: proofCommit,
    notesPath: 'RESEARCH.md',
    proofPath: 'generated/p/Submission.lean',
  });
  expect(visible.artifacts.artifacts[0]).toMatchObject({
    file: 'generated/p/Submission.lean',
    fileSha256: 'file-hash',
    sha256: 'code-hash',
    declarations: [{ name: 'Original.consumer', sha256: 'declaration-hash', draft: false }],
  });
  expect(visible.summary).toBe(record.summary);
  expect(visible.remainingObligations).toEqual(record.remainingObligations);
  expect(visible.lemmaRequests).toEqual([proposed]);
  expect(visible.actualReferences).toBeUndefined();
  expect(visible.actualReferenceSource.sourceCommit).toBe(proof.references!.sourceCommit);
  expect(context.message).not.toMatch(/LOCAL_ONLY_ARTIFACT_HEADER|LOCAL_ONLY_DIAGNOSTICS|DUPLICATE_DELIVERY_RECEIPT/u);
  expect(contextLine(context.message, 'Lean references for consumer:')).toEqual(proof.references);
  expect(context.manifest.omitted).toContainEqual({
    id: 'delivery:recoverable:details',
    kind: 'delivery',
    reason: 'advisory-details-by-reference',
  });
  expect(context.manifest.usedBytes).toBeLessThan(16000);
  expect(record).toEqual(original);
});

it('preserves a complete shared research finding once, with its immutable notes source', () => {
  const task: CooperativeTask = {
    id: 'research',
    kind: 'research',
    objective: 'Find the missing inference',
    dependsOn: [],
    revision: 0,
  };
  const finding = 'Intermediate estimate. '.repeat(200) + 'TAIL_MATHEMATICAL_ARGUMENT';
  const record: DeliveryRecord = {
    ...delivery(task, 'research-finding', finding),
    kind: 'research',
    status: 'advisory',
    commit: proofCommit,
    sourceDigest: 'finding-source',
  };
  const context = compileTaskContext({
    ...input([], assign(task)),
    cooperation: { tasks: [{ ...node(task), finding }], deliveries: [record] },
  });
  const visible = contextLine(context.message, 'Advisory finding for research:');
  expect(visible).toEqual({
    taskId: task.id,
    taskDigest: taskVersion(task),
    finding,
    savedSource: {
      deliveryId: record.id,
      commit: proofCommit,
      notesPath: 'RESEARCH.md',
      sourceDigest: 'finding-source',
    },
  });
  expect(context.message.match(/TAIL_MATHEMATICAL_ARGUMENT/gu)).toHaveLength(1);
  const delivered = contextLine(
    context.message,
    'Current-version delivery selected for this task (advisory; retain unproved obligations):',
  );
  expect(delivered.summary).toBeUndefined();
  expect(delivered.summarySource).toBe('finding:research');
  expect(context.manifest.omitted.some(item => item.id.endsWith(':summary-tail'))).toBe(false);
});

it('binds a complete JSON research finding to its short delivery summary using the host digest', () => {
  const task: CooperativeTask = {
    id: 'research',
    kind: 'research',
    objective: 'Find the missing inference',
    dependsOn: [],
    revision: 0,
  };
  const summary = 'A new exact bridge is available.';
  const finding = JSON.stringify({
    taskId: task.id,
    summary,
    argument: 'A full mathematical step. '.repeat(400),
    remainingObligations: ['TAIL_REQUIRED_ANALYTIC_PREMISE'],
  });
  const record: DeliveryRecord = {
    ...delivery(task, 'host-bound-finding', summary),
    kind: 'research',
    status: 'advisory',
    commit: proofCommit,
    findingDigest: mathDigest(finding),
  };
  const context = compileTaskContext({
    ...input([], assign(task)),
    cooperation: { tasks: [{ ...node(task), finding }], deliveries: [record] },
  });
  expect(contextLine(context.message, 'Advisory finding for research:')).toEqual({
    taskId: task.id,
    taskDigest: taskVersion(task),
    finding,
    savedSource: { deliveryId: record.id, commit: proofCommit, notesPath: 'RESEARCH.md' },
  });
  expect(context.message.match(/TAIL_REQUIRED_ANALYTIC_PREMISE/gu)).toHaveLength(1);
  expect(
    contextLine(
      context.message,
      'Current-version delivery selected for this task (advisory; retain unproved obligations):',
    ),
  ).toMatchObject({ findingDigest: record.findingDigest, summarySource: 'finding:research' });
});

it('does not fall back to equal summary text when a supplied finding digest mismatches', () => {
  const task = lemma('consumer'),
    finding = 'A current mathematical observation.';
  const record: DeliveryRecord = {
    ...delivery(task, 'mismatched-finding', finding),
    kind: 'research',
    status: 'advisory',
    commit: proofCommit,
    findingDigest: mathDigest('an earlier finding'),
  };
  const context = compileTaskContext({
    ...input([], assign(task)),
    cooperation: { tasks: [{ ...node(task), finding }], deliveries: [record] },
  });
  expect(contextLine(context.message, 'Advisory finding for consumer:')).toEqual({
    taskId: task.id,
    taskDigest: taskVersion(task),
    finding,
  });
  const visible = contextLine(
    context.message,
    'Current-version delivery selected for this task (advisory; retain unproved obligations):',
  );
  expect(visible.summarySource).toBeUndefined();
  expect(visible.summary).toBe(finding);
});

it.each(['', '   ', undefined])('does not refer to a nonexistent finding section for an empty finding %s', finding => {
  const task = lemma('consumer'),
    record: DeliveryRecord = {
      ...delivery(task, 'empty-finding', finding ?? ''),
      kind: 'research',
      status: 'advisory',
      commit: proofCommit,
      findingDigest: mathDigest(finding ?? ''),
    };
  const context = compileTaskContext({
    ...input([], assign(task)),
    cooperation: { tasks: [{ ...node(task), finding }], deliveries: [record] },
  });
  const visible = contextLine(
    context.message,
    'Current-version delivery selected for this task (advisory; retain unproved obligations):',
  );
  expect(visible.summarySource).toBeUndefined();
  expect(visible.summary).toBe(finding ?? '');
  expect(context.manifest.included.some(item => item.id === 'finding:consumer')).toBe(false);
  expect(context.message).not.toContain('Advisory finding for consumer:');
});

it('preserves a nonduplicate delivery summary in full instead of clipping its mathematical tail', () => {
  const task = lemma('consumer'),
    summary = 'A substantive argument. '.repeat(150) + 'EXACT_CLOSING_INFERENCE';
  const record: DeliveryRecord = {
    ...delivery(task, 'complete-summary', summary),
    kind: 'research',
    status: 'advisory',
  };
  const context = compileTaskContext({
    ...input([], assign(task)),
    cooperation: { tasks: [{ ...node(task), finding: 'A distinct observation.' }], deliveries: [record] },
  });
  expect(
    contextLine(
      context.message,
      'Current-version delivery selected for this task (advisory; retain unproved obligations):',
    ).summary,
  ).toBe(summary);
  expect(context.message).toContain('A distinct observation.');
  expect(context.manifest.omitted.some(item => item.id.endsWith(':summary-tail'))).toBe(false);
});

it('retains the full finding when its delivery metadata exceeds the optional allowance', () => {
  const task = lemma('consumer'),
    finding = 'The key inference is now explicit.';
  const record: DeliveryRecord = {
    ...delivery(task, 'large-metadata', finding),
    kind: 'research',
    status: 'advisory',
    statement: 'LARGE_OPTIONAL_METADATA '.repeat(4000),
    commit: proofCommit,
  };
  const context = compileTaskContext({
    ...input([], assign(task)),
    cooperation: { tasks: [{ ...node(task), finding }], deliveries: [record] },
  });
  expect(contextLine(context.message, 'Advisory finding for consumer:')).toMatchObject({
    finding,
    savedSource: { deliveryId: record.id, commit: proofCommit, notesPath: 'RESEARCH.md' },
  });
  expect(context.manifest.omitted).toContainEqual({
    id: 'delivery:large-metadata',
    kind: 'delivery',
    reason: 'optional-budget',
  });
  expect(context.manifest.optionalBytes).toBeLessThanOrEqual(DEFAULT_OPTIONAL_TASK_CONTEXT_BYTES);
});

it('prioritizes mathematical findings ahead of duplicate delivery metadata', () => {
  const task = lemma('consumer'),
    finding = 'SUBSTANTIVE_PROOF_STEP '.repeat(40);
  const record: DeliveryRecord = {
    ...delivery(task, 'competing-metadata', finding),
    kind: 'research',
    status: 'advisory',
    statement: 'OPTIONAL_METADATA '.repeat(100),
    commit: proofCommit,
  };
  const context = compileTaskContext({
    ...input([], assign(task)),
    maxOptionalContextBytes: 3000,
    cooperation: { tasks: [{ ...node(task), finding }], deliveries: [record] },
  });
  expect(contextLine(context.message, 'Advisory finding for consumer:').finding).toBe(finding);
  expect(context.manifest.omitted).toContainEqual({
    id: 'delivery:competing-metadata',
    kind: 'delivery',
    reason: 'optional-budget',
  });
  expect(context.manifest.optionalBytes).toBeLessThanOrEqual(3000);
});

it('omits an oversized finding as a whole and records its source and omitted manifest id', () => {
  const task = lemma('consumer'),
    finding = 'DO_NOT_SHOW_A_PARTIAL_ARGUMENT '.repeat(1000);
  const record: DeliveryRecord = {
    ...delivery(task, 'oversized-finding', finding),
    kind: 'research',
    status: 'advisory',
    commit: proofCommit,
  };
  const context = compileTaskContext({
    ...input([], assign(task)),
    maxOptionalContextBytes: 2000,
    cooperation: { tasks: [{ ...node(task), finding }], deliveries: [record] },
  });
  expect(context.message).not.toContain('DO_NOT_SHOW_A_PARTIAL_ARGUMENT');
  expect(context.manifest.omitted).toContainEqual({
    id: 'finding:consumer',
    kind: 'finding',
    reason: 'optional-budget',
  });
  expect(
    contextLine(
      context.message,
      'Current-version delivery selected for this task (advisory; retain unproved obligations):',
    ),
  ).toMatchObject({
    summarySource: 'finding:consumer',
    savedSource: { commit: proofCommit, notesPath: 'RESEARCH.md' },
  });
});

it.each(['superseded', 'stale-task', 'stale-dependency'] as const)(
  'does not attribute a current finding to a %s research source',
  variant => {
    const dependency = lemma('dependency'),
      task = lemma('consumer', [dependency.id]),
      finding = JSON.stringify({ summary: 'Current mathematical observation.' });
    const record: DeliveryRecord = {
      ...delivery(task, 'invalid-source', 'Current mathematical observation.'),
      kind: 'research',
      status: 'advisory',
      commit: proofCommit,
      findingDigest: mathDigest(finding),
      ...(variant === 'superseded'
        ? { status: 'superseded' }
        : variant === 'stale-task'
          ? { taskDigest: 'old-task-version' }
          : { dependencies: [{ taskId: dependency.id, taskDigest: 'old-dependency-version' }] }),
    };
    const context = compileTaskContext({
      ...input([], assign(task)),
      cooperation: { tasks: [{ ...node(task), finding }, node(dependency)], deliveries: [record] },
    });
    expect(contextLine(context.message, 'Advisory finding for consumer:')).toEqual({
      taskId: task.id,
      taskDigest: taskVersion(task),
      finding,
    });
    expect(context.manifest.omitted).toContainEqual({
      id: 'delivery:invalid-source',
      kind: 'delivery',
      reason: variant === 'superseded' ? 'superseded' : 'stale-version',
    });
  },
);

it('uses an unconditional shared wrapper as the boundary for hidden implementation prerequisites', () => {
  const wrapper = { ...lemma('wrapper', ['private_implementation']), sharing: 'problem' as const },
    consumer = lemma('consumer', [wrapper.id]),
    action = assign(consumer);
  action.assignment.dependencies = [
    { taskId: wrapper.id, taskDigest: taskVersion(wrapper) },
    { taskId: 'private_implementation', taskDigest: 'host-pinned-private-version' },
  ];
  const context = compileTaskContext(
    input([node(consumer), { ...node(wrapper), status: 'integrated', integratedCheck: checked(wrapper) }], action),
  );
  expect(context.manifest.requiredTaskIds).toEqual(['consumer', 'wrapper']);
  expect(context.manifest.omitted).toContainEqual({
    id: 'interface:private_implementation',
    kind: 'interfaces',
    reason: 'encapsulated-private-dependency',
  });
  expect(context.message).toContain('kernel-receipt');
  expect(context.message).toContain(proofCommit);
  expect(context.message).not.toContain('PRIVATE_PROOF_BODY');
});

it('keeps submitted-source and disposable verifier projection commits distinct for shared wrappers', () => {
  const wrapper = { ...lemma('wrapper', ['private_implementation']), sharing: 'problem' as const },
    consumer = lemma('consumer', [wrapper.id]);
  const projectionCommit = 'c'.repeat(40),
    proof = checked(wrapper);
  const projected = {
    ...proof,
    verification: {
      ...proof.verification,
      targetCommit: projectionCommit,
      results: proof.verification.results.map(result => ({ ...result, targetCommit: projectionCommit })),
    },
  };
  const context = compileTaskContext(
    input([node(consumer), { ...node(wrapper), status: 'integrated', integratedCheck: projected }], assign(consumer)),
  );
  expect(context.message).toContain(proofCommit);
  expect(context.message).toContain(projectionCommit);
  expect(context.manifest.omitted).toContainEqual({
    id: 'interface:private_implementation',
    kind: 'interfaces',
    reason: 'encapsulated-private-dependency',
  });
});

it('does not let one closed wrapper hide an unrelated missing assignment input', () => {
  const wrapper = { ...lemma('wrapper', ['private_implementation']), sharing: 'problem' as const },
    consumer = lemma('consumer', [wrapper.id]),
    action = assign(consumer);
  action.assignment.dependencies = [
    { taskId: 'private_implementation', taskDigest: 'host-pinned-private-version' },
    { taskId: 'unrelated_missing_input', taskDigest: 'unrelated-version' },
  ];
  expect(() =>
    compileTaskContext(
      input([node(consumer), { ...node(wrapper), status: 'integrated', integratedCheck: checked(wrapper) }], action),
    ),
  ).toThrow('math_context_missing_required:dependency:unrelated_missing_input');
});

it('retains an entire fitting checkpoint and its required mathematical interfaces', () => {
  const task = lemma('current', [], '∀ n : Nat, ' + 'n = n ∧ '.repeat(1000) + 'True');
  const checkpoint = 'Current proof checkpoint.\n' + 'details '.repeat(3000) + 'NEXT_MATHEMATICAL_STEP';
  const context = compileTaskContext({ ...input([node(task)], assign(task)), checkpoint });
  expect(context.message).toContain(JSON.stringify(task.type));
  expect(context.message).toContain(checkpoint);
  expect(context.manifest.included).toContainEqual(
    expect.objectContaining({ id: 'checkpoint-source', required: true }),
  );
  expect(context.manifest.omitted.some(item => item.id.startsWith('checkpoint'))).toBe(false);
});

it('refuses to hide an unresolved condition behind a shared wrapper', () => {
  const wrapper = { ...lemma('wrapper', ['private_implementation']), sharing: 'problem' as const },
    consumer = lemma('consumer', [wrapper.id]);
  expect(() =>
    compileTaskContext(
      input(
        [
          node(consumer),
          {
            ...node(wrapper),
            status: 'integrated',
            integratedCheck: checked(wrapper, [{ taskId: 'private_implementation', taskDigest: 'private-version' }]),
          },
        ],
        assign(consumer),
      ),
    ),
  ).toThrow('math_context_missing_required:condition:private_implementation');
});

it('does not expose an unrelated private blocker or recurrence basis in a scoped prompt', () => {
  const task = { ...lemma('task'), groupId: 'public' },
    base = input([node(task)], assign(task));
  const blocker = {
    id: 'private-blocker',
    taskId: 'private-task',
    groupId: 'private',
    taskDigest: 'private-version',
    mechanism: 'PRIVATE_MECHANISM',
    scope: 'PRIVATE_SCOPE',
    basis: { secret: 'PRIVATE_BASIS' },
    status: 'parked',
  };
  const context = compileTaskContext({
    ...base,
    cooperation: { ...base.cooperation!, blockers: [blocker] } as TaskContextInput['cooperation'],
  });
  expect(context.message).not.toMatch(/PRIVATE_(?:MECHANISM|SCOPE|BASIS)/u);
  expect(context.manifest.omitted).toContainEqual({
    id: 'blocker:private-blocker',
    kind: 'blocker',
    reason: 'outside-task-scope',
  });
});

it('requires immutable source retrieval and exact original target headers', () => {
  const task: CooperativeTask = {
    id: 'goal',
    kind: 'goal',
    objective: 'Prove target',
    dependsOn: [],
    revision: 0,
    theoremName: 'Original.target',
    proofPath: 'Submission.lean',
  };
  const context = compileTaskContext(input([node(task)], assign(task)));
  expect(context.message).toContain('theorem target (h : n > 0) : n > 0');
  expect(() =>
    compileTaskContext({ ...input([node(task)], assign(task)), problem: { ...problem, baseCommit: '' } }),
  ).toThrow('math_context_missing_required:frozen-source-commit');
});

it('preserves source variables, scopes, instances and frozen definitions while removing original proof bodies', () => {
  const source =
    'import Mathlib.Data.Nat.Basic\nnamespace Frozen\nsection WithVariables\nvariable (n : Nat)\n' +
    'local instance localNat : Inhabited Nat := ⟨17⟩\n' +
    'def fixedValue : Nat := 17\n' +
    'theorem previous : True := by\n  -- ORIGINAL_PROOF_BODY\n  trivial\n' +
    'def target : Nat := by\n  exact 99 -- ORIGINAL_TARGET_BODY\nend WithVariables\nend Frozen\n';
  const projected = frozenSourceContext(
    {
      ...problem,
      declarations: {},
      targets: [{ proofPath: 'Submission.lean', theoremName: 'Frozen.target', declarationHash: 'frozen-target' }],
    },
    'Submission.lean',
    source,
  );
  expect(projected).toContain('namespace Frozen\nsection WithVariables\nvariable (n : Nat)');
  expect(projected).toContain('local instance localNat : Inhabited Nat := ⟨17⟩');
  expect(projected).toContain('def fixedValue : Nat := 17');
  expect(projected).not.toContain('ORIGINAL_PROOF_BODY');
  expect(projected).not.toContain('ORIGINAL_TARGET_BODY');
  expect(projected).not.toContain('exact 99');
  expect(projected).toContain('end WithVariables\nend Frozen');
});

describe('initial single-solver workspace context', () => {
  const file = 'Submission.lean';
  const solo = {
    ...input([]),
    cooperation: undefined,
    soloWorkspace: true,
    problem: { ...problem, trustedFiles: { 'Challenge.lean': mathDigest(formal) } },
    feedback: 'CURRENT_CHECK_FEEDBACK',
  };
  const sourceMarker = 'Proof body omitted by the host context compiler';

  it('sends one complete statement and records the manifest separately from the prompt', () => {
    const { message, manifest } = compileTaskContext(solo);
    expect(message.match(/variable \(n : Nat\)/g)).toHaveLength(1);
    for (const text of [
      formal,
      problem.targets[0]!.theoremName,
      JSON.stringify(problem.contract.assumptions),
      solo.feedback,
      baseCommit,
      'generated/p/Submission.lean',
      'git show COMMIT:PATH',
    ])
      expect(message).toContain(text);
    expect(message).not.toContain('Context compilation manifest:');
    expect(message).not.toContain(sourceMarker);
    expect(message).not.toContain('Frozen declaration order by file:');
    expect(manifest.included.map(item => item.id)).toEqual(
      expect.arrayContaining([
        'original-problem',
        'original-assumptions',
        'frozen-sources',
        'current-feedback',
        'original-targets',
      ]),
    );
    expect(manifest.contentDigest).toBe(mathDigest(JSON.stringify({ instructions: solo.instructions, message })));
    expect(manifest.usedBytes).toBe(Buffer.byteLength(solo.instructions) + Buffer.byteLength(message));
  });

  it('keeps all targets and assumptions for multiple owned Lean files without projecting their sources', () => {
    const otherFile = 'Helper.lean';
    const multi = compileTaskContext({
      ...solo,
      problem: {
        ...solo.problem,
        ownedFiles: [file, otherFile],
        targets: [...problem.targets, { ...problem.targets[0]!, theoremName: 'Original.other', proofPath: otherFile }],
      },
      frozenContexts: undefined,
    });
    for (const text of [
      formal,
      'generated/p/Submission.lean',
      'generated/p/Helper.lean',
      'Original.target',
      'Original.other',
      JSON.stringify(problem.contract.assumptions),
      solo.feedback,
    ])
      expect(multi.message).toContain(text);
    expect(multi.message).not.toContain('original-type');
    expect(multi.message).not.toContain(sourceMarker);
    expect(multi.message).not.toContain('Frozen declaration order by file:');
  });

  it('points to the immutable statement when too large to inline', () => {
    const large = formal + ' '.repeat(COMPACT_CONTEXT_SOURCE_BYTES);
    const largeProblem = {
      ...solo.problem,
      contract: { ...problem.contract, formalStatement: large },
      trustedFiles: { 'Challenge.lean': mathDigest(large) },
    };
    const cited = compileTaskContext({
      ...solo,
      problem: largeProblem,
      frozenContexts: undefined,
    });
    expect(cited.message).toContain('generated/p/Challenge.lean');
    expect(cited.message).toContain(baseCommit);
    expect(cited.message).toContain('git show COMMIT:PATH');
    expect(cited.message).not.toContain(large);
  });

  it.each([
    { soloWorkspace: false },
    { cooperation: { tasks: [] } },
    { action: { kind: 'lead' as const, seedCommit: baseCommit } },
    { compactedResume: true },
    { taskSwitch: true },
  ])('preserves the usual dispatch for %o', override => {
    const { message } = compileTaskContext({ ...solo, ...override });
    expect(message).toContain('Context compilation manifest:');
    if (!('taskSwitch' in override)) expect(message).toContain(sourceMarker);
  });
});

describe('compact context for a source above 64 KiB', () => {
  const proofMarker = '\n/- Proof body omitted by the host context compiler. -/\n',
    bodyMarker = '\n/- body omitted -/\n';
  const frozenProblem = {
    ...problem,
    declarations: {},
    targets: [{ proofPath: 'Submission.lean', theoremName: 'Frozen.previous', declarationHash: 'frozen-target' }],
  } as unknown as SolverProblem;
  // A UTF-8 comment pads the source to an exact byte size.
  const padded = (bytes: number, body: string) => {
    const pad = bytes - Buffer.byteLength(body) - 7;
    return `/- ${'é'.repeat(pad >> 1)}${'x'.repeat(pad & 1)} -/\n${body}`;
  };
  const body = [
    'namespace Frozen',
    'def short : Nat := 17',
    `def long : Nat :=\n  ${Array.from({ length: 12 }, (_, index) => index).join(' + ')} -- LONG_BODY`,
    'instance fields : Inhabited Nat where\n  default := 1 + 2 + 3 + 4 + 5 + 6 + 7 + 8 + 9 -- FIELD_BODY',
    'theorem previous : True := by\n  trivial -- ORIGINAL_PROOF_BODY',
    'end Frozen',
    '',
  ].join('\n');
  const note = (bytes: number) =>
    `/- Host context note: this ${bytes}-byte source is shown compactly. Definition and instance bodies ` +
    'over 32 bytes appear as "body omitted"; read them with git show COMMIT:PATH from this file\'s frozen-sources entry. -/\n';

  it('keeps a 64 KiB source unchanged apart from proof bodies', () => {
    const source = padded(COMPACT_CONTEXT_SOURCE_BYTES, body);
    expect(Buffer.byteLength(source)).toBe(COMPACT_CONTEXT_SOURCE_BYTES);
    expect(frozenSourceContext(frozenProblem, 'Submission.lean', source)).toBe(
      source.slice(0, source.indexOf(' by\n  trivial')) + proofMarker + 'end Frozen\n',
    );
  });

  it('omits long definition and instance bodies one byte above it, keeping short ones and every header', () => {
    const source = padded(COMPACT_CONTEXT_SOURCE_BYTES + 1, body);
    expect(Buffer.byteLength(source)).toBe(COMPACT_CONTEXT_SOURCE_BYTES + 1);
    expect(frozenSourceContext(frozenProblem, 'Submission.lean', source)).toBe(
      note(COMPACT_CONTEXT_SOURCE_BYTES + 1) +
        source.slice(0, source.indexOf('namespace Frozen')) +
        'namespace Frozen\ndef short : Nat := 17\ndef long : Nat :=' +
        bodyMarker +
        'instance fields : Inhabited Nat where' +
        bodyMarker +
        'theorem previous : True :=' +
        proofMarker +
        'end Frozen\n',
    );
  });

  it('stops each cut before the next declaration of a mutual block', () => {
    const block =
      'mutual\n\ndef Term.size : Nat → Nat\n    | 0 => 0 + 0 + 0 + 0 + 0 + 0 + 0 + 0\n    | n + 1 => Formula.size n + 1\n' +
      '  def Formula.size : Nat → Nat\n    | 0 => 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1\n    | n + 1 => Term.size n + 1\n\nend\n';
    const source = padded(COMPACT_CONTEXT_SOURCE_BYTES + 1, block);
    expect(frozenSourceContext(frozenProblem, 'Submission.lean', source)).toBe(
      note(COMPACT_CONTEXT_SOURCE_BYTES + 1) +
        source.slice(0, source.indexOf('mutual')) +
        'mutual\n\ndef Term.size : Nat → Nat\n    ' +
        bodyMarker +
        'def Formula.size : Nat → Nat\n    ' +
        bodyMarker +
        'end\n',
    );
  });

  it('cites a large statement by its frozen file instead of repeating it', () => {
    const compile = (statement: string, trusted: boolean) => {
      const large = {
        ...problem,
        contract: { ...problem.contract, formalStatement: statement },
        trustedFiles: trusted ? { 'lakefile.lean': mathDigest('other'), 'Challenge.lean': mathDigest(statement) } : {},
      } as SolverProblem;
      return compileTaskContext({
        ...input([]),
        problem: large,
        frozenContexts: { 'Submission.lean': frozenSourceContext(large, 'Submission.lean', statement) },
      }).message;
    };
    const copies = (message: string, statement: string) => message.split(statement.slice(0, 200)).length - 1;
    const atLimit = padded(COMPACT_CONTEXT_SOURCE_BYTES, formal),
      above = padded(COMPACT_CONTEXT_SOURCE_BYTES + 1, formal);
    expect(compile(atLimit, true)).toContain(
      `Original problem:\n${atLimit}\n\nFrozen assumptions and problem identity:`,
    );
    expect(copies(compile(atLimit, true), atLimit)).toBe(2);
    const cited = compile(above, true);
    expect(JSON.parse(cited.split('Original problem:\n')[1].split('\n')[0])).toEqual({
      commit: baseCommit,
      path: 'generated/p/Challenge.lean',
      bytes: COMPACT_CONTEXT_SOURCE_BYTES + 1,
      sha256: mathDigest(above),
      retrieval: expect.stringContaining('git show COMMIT:PATH'),
    });
    expect(copies(cited, above)).toBe(1);
    // Without a frozen copy to cite, the statement stays inline.
    expect(compile(above, false)).toContain(`Original problem:\n${above}\n\nFrozen assumptions and problem identity:`);
  });
});

it('requires the selected alternative route closing and prerequisite interfaces beyond ordinary dependsOn', () => {
  const target: CooperativeTask = {
    id: 'target',
    kind: 'goal',
    objective: 'Prove target',
    dependsOn: [],
    revision: 0,
    theoremName: 'Original.target',
    proofPath: 'Submission.lean',
  };
  const premise = lemma('route_premise'),
    closing = lemma('route_closing', [premise.id], '∀ n : Nat, n > 0 → n > 0');
  const route = {
    id: 'selected',
    targetTaskId: target.id,
    prerequisiteTaskIds: [premise.id],
    closingTaskId: closing.id,
  };
  const action = assign(target);
  action.assignment.routeId = route.id;
  const context = compileTaskContext({
    ...input([node(target), node(premise), node(closing)], action),
    cooperation: {
      tasks: [{ ...node(target), alternativeRoutes: [route] }, node(premise), node(closing)],
      proofRoutes: [route],
    },
  });
  expect(context.manifest.requiredTaskIds).toEqual(['target', 'route_premise', 'route_closing']);
  expect(context.manifest.included).toContainEqual(expect.objectContaining({ id: 'route:selected', required: true }));
  expect(context.message).toContain(JSON.stringify(closing.type));
});

it('includes every visible version-bound assignment input as a mandatory interface', () => {
  const consumer = lemma('consumer'),
    inputTask = lemma('actual_lean_input'),
    action = assign(consumer);
  action.assignment.dependencies = [{ taskId: inputTask.id, taskDigest: taskVersion(inputTask) }];
  const context = compileTaskContext(input([node(consumer), node(inputTask)], action));
  expect(context.manifest.requiredTaskIds).toEqual(['consumer', 'actual_lean_input']);
});

it('fails closed for unavailable frozen context instead of substituting a context digest', () => {
  expect(() => compileTaskContext({ ...input([]), frozenContexts: undefined })).toThrow(
    'math_context_missing_required:frozen-context:Submission.lean',
  );
  expect(() =>
    buildResearchContext({ ...problem, workspace: '/unavailable-frozen-repository' }, {} as SolverRunState, {
      root: '/runtime',
      worktree: '/unavailable-frozen-worktree',
      environment: {},
      taskText: 'Prove',
      retrievalRoot: '/library',
    }),
  ).toThrow('math_context_missing_required:frozen-source:Submission.lean');
});

const contextLine = (message: string, label: string) => JSON.parse(message.split(`${label}\n`)[1].split('\n')[0]);
const compiledGraph = (message: string): any[] => contextLine(message, 'Lead task graph and host feedback:');

function referenceProof(task: CooperativeTask, sourceCommit = proofCommit): TaskProof {
  const input = { file: 'Submission.lean', name: 'shared_support', digest: 'same-interface-digest' },
    declaration = { file: input.file, name: input.name },
    references = {
      sourceCommit,
      environmentDigest: 'fixed-environment',
      contextDigest: 'fixed-context',
      root: { file: 'Submission.lean', name: task.theoremName! },
      inputs: [input, input],
      proof: [declaration, declaration],
      statement: [declaration],
      tasks: [],
    };
  return {
    ...checked(task),
    references,
    conditions: [],
    verification: {
      ...checked(task).verification,
      targetCommit: 'd'.repeat(40),
      results: checked(task).verification.results.map(result => ({
        ...result,
        receiptId: `receipt-${task.id}`,
        targetCommit: 'd'.repeat(40),
      })),
    },
  };
}

it('shows exact proof identities and available Lean references without a decoding step', () => {
  const task = lemma('current'),
    dependency = lemma('needed'),
    unrelated = lemma('unrelated');
  const current = { ...task, dependsOn: [dependency.id] };
  const proof = referenceProof(dependency, '1'.repeat(40));
  const records = [
    node(current),
    { ...node(dependency), status: 'integrated' as const, integratedCheck: proof },
    { ...node(unrelated), status: 'integrated' as const, integratedCheck: referenceProof(unrelated) },
  ];
  const original = structuredClone(records);
  const context = compileTaskContext(input(records, assign(current)));
  const row = compiledGraph(context.message).find(task => task.id === dependency.id);
  expect(row.evidence).toMatchObject({
    commit: proof.commit,
    path: path.posix.join(problem.projectRelative, dependency.proofPath!),
    sourceDigest: proof.sourceDigest,
    taskDigest: proof.taskDigest,
    verification: { targetCommit: proof.verification.targetCommit, receipts: proof.verification.results },
    references: {
      sourceCommit: proof.references!.sourceCommit,
      environmentDigest: proof.references!.environmentDigest,
      contextDigest: proof.references!.contextDigest,
    },
  });
  expect(contextLine(context.message, 'Lean references for needed:')).toEqual(proof.references);
  expect(context.message).not.toContain('Lean references for unrelated:');
  expect(context.message).not.toContain('Complete evidence reference dictionary');
  expect(records).toEqual(original);
});

it('keeps exact interfaces and locators under budget when complete evidence inventories are too large', () => {
  const tasks = Array.from({ length: 60 }, (_, index) =>
    lemma(`checkpoint${index}`, [], `∀ n : Nat, ${'n = n ∧ '.repeat(80)}True`),
  );
  const inputs = Array.from({ length: 60 }, (_, index) => ({
    file: 'Submission.lean',
    name: `shared_long_declaration_name_${index}`,
    digest: String(index).padStart(64, '0'),
  }));
  const declarationRefs = inputs.map(({ file, name }) => ({ file, name }));
  const records = tasks.map(task => ({
    ...node(task),
    status: 'integrated' as const,
    integratedCheck: {
      ...referenceProof(task),
      references: { ...referenceProof(task).references!, inputs, proof: declarationRefs, statement: declarationRefs },
    },
  }));
  const context = compileTaskContext(input(records)),
    graph = compiledGraph(context.message);
  expect(Buffer.byteLength(canonicalMathJson(records))).toBeGreaterThan(DEFAULT_TASK_CONTEXT_BYTES);
  expect(context.manifest.usedBytes).toBeLessThanOrEqual(DEFAULT_TASK_CONTEXT_BYTES);
  expect(context.manifest.requiredTaskIds).toEqual(tasks.map(task => task.id));
  expect(graph.map(row => row.type)).toEqual(tasks.map(task => task.type));
  expect(context.message).toContain('matching task ID in worktree-root COOPERATION.json tasks');
  for (const [index, row] of graph.entries()) {
    const proof = records[index].integratedCheck;
    expect(row.evidence).toMatchObject({
      commit: proof.commit,
      sourceDigest: proof.sourceDigest,
      taskDigest: proof.taskDigest,
      verification: { receipts: proof.verification.results },
    });
    expect(row.evidence.references.inputs).toBeUndefined();
  }
});

it('does not replace distinct or absent failed receipt targets with an enclosing verifier commit', () => {
  const task = lemma('failed'),
    proof = checked(task);
  proof.passed = false;
  proof.verification.results = [
    { receiptId: 'distinct', status: 'kernel_rejected', targetCommit: 'e'.repeat(40) },
    { receiptId: 'absent', status: 'kernel_rejected' },
  ] as TaskProof['verification']['results'];
  const context = compileTaskContext(input([{ ...node(task), proof }])),
    row = compiledGraph(context.message)[0];
  expect(row.evidence.verification.receipts).toEqual(proof.verification.results);
});

const lead = { kind: 'lead' as const, seedCommit: baseCommit };
const originalGoal = (dependencies: readonly string[] = []) =>
  node({ ...lemma('original_goal', dependencies), kind: 'goal', theoremName: 'Original.target' });
function freshlyChecked(task: CooperativeTask, conditions: TaskProof['conditions'] = []): TaskRecord {
  const proof = referenceProof(task);
  proof.conditions = conditions;
  markTaskAcceptance(proof);
  return { ...node(task), status: 'integrated', integratedCheck: proof };
}
const helperCatalog = (message: string): any[] =>
  contextLine(
    message,
    'Checked helpers outside the current open-task closure (retrieve before using; recorded, not replayed):',
  ).helpers;
const taskRecordIndex = (message: string): any[] =>
  contextLine(
    message,
    'Other visible task records outside the current goal and requested-input closure (retrieve exact interfaces before use):',
  ).tasks;

it('keeps displayed task policies valid for a plan while preserving independent execution states', () => {
  const policies = [undefined, 'active', 'paused', 'stopped'] as const,
    execution = ['pending', 'running', 'blocked', 'integrated'] as const;
  const records = policies.map((status, index): TaskRecord => {
    const task = { ...lemma(`policy_${index}`), ...(status ? { status } : {}) };
    return index === 3 ? freshlyChecked(task) : { ...node(task), status: execution[index] };
  });
  records.push(originalGoal(records.map(record => record.task.id)));
  const before = canonicalMathJson(records),
    context = compileTaskContext({ ...input(records, lead), maxOptionalContextBytes: 0 }),
    graph = compiledGraph(context.message);
  for (const record of records)
    expect(graph.find(row => row.id === record.task.id)).toMatchObject({
      status: record.task.status ?? 'active',
      executionStatus: record.status,
    });
  const copied = parseCooperationPlan(problem, { tasks: graph });
  expect(copied.tasks.map(task => task.status)).toEqual(['active', 'active', 'paused', 'stopped', 'active']);
  for (const status of execution)
    expect(() =>
      parseCooperationPlan(problem, {
        tasks: graph.map(row => (row.id === 'policy_0' ? { ...row, status } : row)),
      }),
    ).toThrow('Task policy status must be active, paused or stopped');
  expect(canonicalMathJson(records)).toBe(before);
});

it('preserves policy and execution status in consumer and optional off-closure task interfaces', () => {
  const helper = node(lemma('assigned_helper')),
    consumer: TaskRecord = { ...originalGoal([helper.task.id]), status: 'running' },
    optional: TaskRecord = { ...node({ ...lemma('other_task'), status: 'stopped' }), status: 'blocked' };
  consumer.task = { ...consumer.task, status: 'paused' };
  const context = compileTaskContext(input([helper, consumer, optional], assign(helper.task))),
    consumers = contextLine(
      context.message,
      'Planned consumer interfaces (read-only mathematical purpose; not premises, proof evidence or permission to edit consumers):',
    ),
    other = contextLine(context.message, 'Other visible task (advisory planning context):');
  expect(consumers).toEqual([
    expect.objectContaining({ id: consumer.task.id, status: 'paused', executionStatus: 'running' }),
  ]);
  expect(other).toMatchObject({ id: optional.task.id, status: 'stopped', executionStatus: 'blocked' });
  expect(context.manifest.included).toContainEqual(
    expect.objectContaining({ id: 'consumer-interfaces', required: true }),
  );
  expect(helper).toMatchObject({ status: 'pending' });
  expect(consumer).toMatchObject({ status: 'running', task: { status: 'paused' } });
  expect(optional).toMatchObject({ status: 'blocked', task: { status: 'stopped' } });
});

it('names valid plan policies and separate execution states in full and warm Lead dispatches', () => {
  const helper: TaskRecord = { ...node({ ...lemma('running_helper'), status: 'paused' }), status: 'running' },
    goal = originalGoal([helper.task.id]),
    records = [helper, goal];
  const context = buildResearchContext(problem, { cooperation: { tasks: records } } as unknown as SolverRunState, {
    root: '/runtime',
    worktree: '/proof',
    environment: {},
    taskText: 'Prove the original target',
    retrievalRoot: '/library',
    assignment: { ...lead, planVersion: 'current-plan' },
    frozenContexts: input([]).frozenContexts,
    maxOptionalContextBytes: 0,
  });
  for (const continuation of [false, true]) {
    const dispatch = finalizeResearchDispatch(context, { continuation });
    expect(dispatch.instructions).toContain(
      'Plan task.status may be active, paused or stopped; omission means active.',
    );
    expect(dispatch.instructions).toContain('Never copy executionStatus values into a plan task.status');
    expect(dispatch.manifest!.optionalBytes).toBe(0);
    if (continuation) {
      expect(dispatch.message).toContain('running_helper lemma status=paused executionStatus=running');
      expect(dispatch.message).toContain('original_goal goal status=active executionStatus=pending');
    } else
      expect(compiledGraph(dispatch.message).find(row => row.id === helper.task.id)).toMatchObject({
        status: 'paused',
        executionStatus: 'running',
      });
  }
});

it('keeps the original-goal closure exact and indexes unrelated unfinished work and checked implementation helpers', () => {
  const implementation = freshlyChecked(lemma('implementation', [], '∀ n : Nat, n + 0 = n')),
    wrapper = freshlyChecked(lemma('wrapper', ['implementation'])),
    goal = originalGoal(['wrapper']);
  const research = node({
    ...lemma('open_research'),
    kind: 'research' as const,
    objective: 'FULL_UNFINISHED_RESEARCH_DESCRIPTION',
    type: undefined,
  });
  const current = node({
    ...lemma('open_proof'),
    objective: 'FULL_UNFINISHED_PROOF_DESCRIPTION',
    premises: ['FULL_UNFINISHED_MATHEMATICAL_PREMISE'],
  });
  const context = compileTaskContext({
      ...input([implementation, wrapper, goal, research, current], lead),
      maxOptionalContextBytes: 0,
    }),
    catalog = helperCatalog(context.message),
    graph = compiledGraph(context.message);
  expect(new Set(context.manifest.requiredTaskIds)).toEqual(new Set(['wrapper', 'original_goal']));
  expect(graph.map(row => row.id)).toEqual(['wrapper', 'original_goal']);
  expect(graph.find(row => row.id === wrapper.task.id).type).toBe(wrapper.task.type);
  expect(context.message).not.toContain('FULL_UNFINISHED_RESEARCH_DESCRIPTION');
  expect(context.message).not.toContain('FULL_UNFINISHED_PROOF_DESCRIPTION');
  expect(context.message).not.toContain('FULL_UNFINISHED_MATHEMATICAL_PREMISE');
  expect(taskRecordIndex(context.message).map(row => row.id)).toEqual(['open_research', 'open_proof']);
  expect(catalog).toHaveLength(1);
  expect(catalog[0]).toMatchObject({
    id: implementation.task.id,
    taskDigest: taskVersion(implementation.task),
    theoremName: implementation.task.theoremName,
    proofPath: implementation.task.proofPath,
    recordDigest: mathDigest(canonicalMathJson(implementation)),
    source: {
      commit: implementation.integratedCheck!.commit,
      path: `${problem.projectRelative}/${implementation.task.proofPath}`,
      sourceDigest: implementation.integratedCheck!.sourceDigest,
    },
  });
  expect(catalog[0].verification).toBeUndefined();
  expect(catalog[0].referenceSource).toBeUndefined();
  expect(context.message).toContain('SHA-256(canonicalMathJson(record)) = row.recordDigest');
  expect(context.message).toContain('not an immutable proof source');
  expect(context.manifest.included).toContainEqual(
    expect.objectContaining({ id: 'checked-helper-catalog', required: true }),
  );
  expect(context.manifest.omitted).toContainEqual({
    id: `interface:${implementation.task.id}`,
    kind: 'interfaces',
    reason: 'advisory-details-by-reference',
  });
});

it('indexes an unrelated unfinished task and catalogs its checked input outside the Lead goal closure', () => {
  const first = freshlyChecked(lemma('first')),
    second = freshlyChecked(lemma('second', ['first'])),
    current = node({ ...lemma('current', ['first']), objective: 'This unfinished task still needs first.' });
  const records = [first, second, originalGoal(['second']), current],
    regular = compileTaskContext({ ...input(records, lead), maxOptionalContextBytes: 0 });
  expect(regular.manifest.requiredTaskIds).not.toContain('first');
  expect(taskRecordIndex(regular.message)).toContainEqual(
    expect.objectContaining({ id: current.task.id, dependsOn: ['first'] }),
  );
  expect(helperCatalog(regular.message).map(row => row.id)).toEqual(['first']);
});

it('preserves the original-goal frontier without reporting encapsulated helper internals as missing', () => {
  const implementation = freshlyChecked(lemma('implementation')),
    wrapper = freshlyChecked(lemma('wrapper', ['implementation'])),
    consumer = node(lemma('consumer', ['wrapper'])),
    goal = originalGoal(['consumer']),
    records = [implementation, wrapper, consumer, goal];
  const baseline = buildProofContinuation(records),
    context = compileTaskContext({ ...input(records, lead), maxOptionalContextBytes: 0 }),
    continuation = contextLine(
      context.message,
      'Unfinished original goals and their current frontier (recorded, not proof acceptance):',
    );
  expect(continuation.goals).toEqual(
    baseline.goals.map(({ taskId, frontier, missingDependencies }) => ({ taskId, frontier, missingDependencies })),
  );
  expect(continuation.goals[0].missingDependencies).toEqual([]);
  expect(continuation.frontier).toEqual(baseline.frontier);
  expect(helperCatalog(context.message).map(row => row.id)).toEqual(['implementation']);
});

it('does not add a Lead helper catalog to an ordinary worker task context', () => {
  const unrelated = freshlyChecked(lemma('unrelated')),
    task = lemma('current');
  const context = compileTaskContext({ ...input([unrelated, node(task)], assign(task)), maxOptionalContextBytes: 0 });
  expect(context.manifest.requiredTaskIds).toEqual(['current']);
  expect(context.manifest.included.some(section => section.id === 'checked-helper-catalog')).toBe(false);
  expect(compiledGraph(context.message).map(row => row.id)).toEqual(['current']);
});

it.each(['restored', 'conditional', 'failed'] as const)(
  'keeps %s helper contracts and all unresolved conditions mandatory',
  kind => {
    const implementation = freshlyChecked(lemma('implementation')),
      wrapper = freshlyChecked(
        lemma('wrapper', ['implementation']),
        kind === 'conditional'
          ? [{ taskId: implementation.task.id, taskDigest: taskVersion(implementation.task) }]
          : [],
      );
    if (kind === 'restored') {
      wrapper.integratedCheck = structuredClone(wrapper.integratedCheck!);
      expect(hasTaskAcceptance(wrapper.integratedCheck)).toBe(false);
    }
    if (kind === 'failed') {
      wrapper.integratedCheck!.passed = false;
      markTaskAcceptance(wrapper.integratedCheck!);
    }
    const context = compileTaskContext({
      ...input([implementation, wrapper, originalGoal(['wrapper'])], lead),
      maxOptionalContextBytes: 0,
    });
    expect(context.manifest.requiredTaskIds).toContain('implementation');
    expect(context.manifest.requiredTaskIds).toContain('wrapper');
    expect(context.manifest.included.some(section => section.id === 'checked-helper-catalog')).toBe(false);
  },
);

it('retains every original-goal alternative route input even when all route helpers are already checked', () => {
  const prerequisite = freshlyChecked(lemma('prerequisite')),
    closing = freshlyChecked(lemma('closing', ['prerequisite'])),
    goal = originalGoal();
  const route = {
    id: 'route',
    targetTaskId: goal.task.id,
    prerequisiteTaskIds: ['prerequisite'],
    closingTaskId: 'closing',
  };
  goal.alternativeRoutes = [route];
  const context = compileTaskContext({ ...input([prerequisite, closing, goal], lead), maxOptionalContextBytes: 0 });
  expect(context.manifest.requiredTaskIds).toEqual(['original_goal', 'prerequisite', 'closing']);
  expect(
    compiledGraph(context.message)
      .map(row => row.type)
      .filter(Boolean),
  ).toEqual([prerequisite.task.type, closing.task.type, goal.task.type]);
});

it('keeps a growing historical helper graph below the unchanged budget without truncating the open contracts', () => {
  const tasks = Array.from({ length: 200 }, (_, index) => ({
      ...lemma(`history${index}`, index ? [`history${index - 1}`] : [], `∀ n : Nat, ${'n = n ∧ '.repeat(200)}True`),
      objective: `Earlier helper ${index}. ${'Saved planning context. '.repeat(50)}`,
    })),
    records = tasks.map(task => freshlyChecked(task)),
    current = node({
      ...lemma('frontier', ['history199']),
      objective: 'COMPLETE_CURRENT_FRONTIER_DESCRIPTION',
      premises: ['COMPLETE_CURRENT_PREMISE'],
    }),
    goal = originalGoal(['frontier']);
  const context = compileTaskContext({ ...input([...records, current, goal], lead), maxOptionalContextBytes: 0 });
  expect(context.manifest.maxBytes).toBe(DEFAULT_TASK_CONTEXT_BYTES);
  expect(context.manifest.mandatoryBytes).toBeLessThan(DEFAULT_TASK_CONTEXT_BYTES * 0.7);
  expect(helperCatalog(context.message)).toHaveLength(199);
  expect(new Set(context.manifest.requiredTaskIds)).toEqual(new Set(['original_goal', 'frontier', 'history199']));
  expect(compiledGraph(context.message).find(row => row.id === 'history199').type).toBe(tasks.at(-1)!.type);
  expect(context.message).toContain('COMPLETE_CURRENT_FRONTIER_DESCRIPTION');
  expect(context.message).toContain('COMPLETE_CURRENT_PREMISE');
  expect(() => compileTaskContext({ ...input([...records, current, goal]), maxOptionalContextBytes: 0 })).toThrow(
    'math_context_mandatory_overflow',
  );
});

it('keeps exact checked helper contracts and evidence inline while making long finished objectives retrievable by digest', () => {
  const helper = freshlyChecked({
      ...lemma('shared_input'),
      objective: 'FINISHED_HELPER_PLAN '.repeat(150),
      premises: ['EXACT_HELPER_PREMISE'],
    }),
    goal = originalGoal(['shared_input']),
    records = [helper, goal],
    original = structuredClone(records);
  const context = compileTaskContext({ ...input(records, lead), maxOptionalContextBytes: 0 }),
    graph = compiledGraph(context.message),
    row = graph.find(item => item.id === helper.task.id),
    encoding = contextLine(
      context.message,
      'Finished task objective references (advisory prose by reference; exact interfaces remain mandatory):',
    );
  expect(context.manifest.requiredTaskIds).toContain(helper.task.id);
  expect(row).toMatchObject({
    id: helper.task.id,
    type: helper.task.type,
    premises: helper.task.premises,
    dependsOn: helper.task.dependsOn,
    taskDigest: taskVersion(helper.task),
    objectiveDigest: mathDigest(helper.task.objective),
    evidence: {
      taskDigest: helper.integratedCheck!.taskDigest,
      commit: helper.integratedCheck!.commit,
      sourceDigest: helper.integratedCheck!.sourceDigest,
      verification: { receipts: helper.integratedCheck!.verification.results },
    },
  });
  expect(row.objective).toBeUndefined();
  expect(context.message).not.toContain('FINISHED_HELPER_PLAN');
  expect(context.message).toContain(goal.task.objective);
  expect(encoding.retrieval).toContain('COOPERATION.json peers by id');
  expect(encoding.retrieval).toContain('UTF-8 SHA-256');
  expect(encoding.retrieval).toContain('not an immutable proof source');
  expect(context.manifest.omitted).toContainEqual({
    id: `objective:${helper.task.id}`,
    kind: 'interfaces',
    reason: 'advisory-details-by-reference',
  });
  expect(records).toEqual(original);
});

it.each(['restored', 'conditional', 'failed'] as const)(
  'never replaces a %s proof task objective with a finished-task reference',
  kind => {
    const helper = freshlyChecked({ ...lemma('required_input'), objective: 'UNRESOLVED_PROOF_PLAN '.repeat(150) });
    if (kind === 'restored') helper.integratedCheck = structuredClone(helper.integratedCheck!);
    if (kind === 'conditional')
      helper.integratedCheck!.conditions = [{ taskId: 'condition', taskDigest: taskVersion(lemma('condition')) }];
    if (kind === 'failed') helper.integratedCheck!.passed = false;
    const context = compileTaskContext({
        ...input([helper, node(lemma('condition')), originalGoal(['required_input'])], lead),
        maxOptionalContextBytes: 0,
      }),
      row = compiledGraph(context.message).find(item => item.id === helper.task.id);
    expect(row.objective).toBe(helper.task.objective);
    expect(row.objectiveDigest).toBeUndefined();
    expect(context.message).toContain('UNRESOLVED_PROOF_PLAN');
  },
);

it('indexes off-closure advisory objectives and leaves worker dependency descriptions complete', () => {
  const completed = node({
    ...lemma('completed_research'),
    kind: 'research' as const,
    type: undefined,
    objective: 'COMPLETED_RESEARCH_OBJECTIVE '.repeat(100),
  });
  completed.status = 'completed';
  const blocked = node({
    ...lemma('blocked_research'),
    kind: 'research' as const,
    type: undefined,
    objective: 'OPEN_RESEARCH_OBJECTIVE '.repeat(100),
  });
  blocked.status = 'blocked';
  const helper = freshlyChecked({ ...lemma('worker_input'), objective: 'WORKER_DEPENDENCY_OBJECTIVE '.repeat(100) }),
    current = node(lemma('current', ['worker_input'])),
    records = [completed, blocked, helper, current, originalGoal(['current'])];
  const leadContext = compileTaskContext({ ...input(records, lead), maxOptionalContextBytes: 0 }),
    graph = compiledGraph(leadContext.message);
  expect(graph.find(row => row.id === completed.task.id)).toBeUndefined();
  expect(taskRecordIndex(leadContext.message)).toContainEqual(
    expect.objectContaining({
      id: completed.task.id,
      status: 'active',
      executionStatus: 'completed',
      recordDigest: mathDigest(canonicalMathJson(completed)),
    }),
  );
  expect(leadContext.message).not.toContain('COMPLETED_RESEARCH_OBJECTIVE');
  expect(leadContext.message).not.toContain('OPEN_RESEARCH_OBJECTIVE');
  expect(taskRecordIndex(leadContext.message)).toContainEqual(
    expect.objectContaining({ id: blocked.task.id, status: 'active', executionStatus: 'blocked' }),
  );
  const workerContext = compileTaskContext({ ...input(records, assign(current.task)), maxOptionalContextBytes: 0 });
  expect(compiledGraph(workerContext.message).find(row => row.id === helper.task.id).objective).toBe(
    helper.task.objective,
  );
  expect(workerContext.manifest.included.some(item => item.id === 'task-objective-reference-encoding')).toBe(false);
});

it('fits a mature Lead graph with many direct checked inputs without raising the fixed context allowance', () => {
  const helpers = Array.from({ length: 60 }, (_, index) =>
    freshlyChecked({
      ...lemma(`direct_input_${index}`, [], `∀ n : Nat, ${'n = n ∧ '.repeat(80)}True`),
      objective: `Finished supporting argument ${index}. ${'Advisory implementation narrative. '.repeat(220)}`,
    }),
  );
  const research = Array.from({ length: 31 }, (_, index) => ({
    ...node({
      ...lemma(`finished_research_${index}`),
      kind: 'research' as const,
      type: undefined,
      objective: `Historical investigation ${index}. ${'Saved advisory research context. '.repeat(120)}`,
    }),
    status: 'completed' as const,
  }));
  const current = node({
      ...lemma(
        'current_frontier',
        helpers.map(node => node.task.id),
      ),
      objective: 'COMPLETE_OPEN_TASK_DESCRIPTION',
      premises: ['COMPLETE_OPEN_TASK_PREMISE'],
    }),
    records = [...helpers, ...research, current, originalGoal(['current_frontier'])];
  expect(Buffer.byteLength(canonicalMathJson(records.map(node => node.task)))).toBeGreaterThan(
    DEFAULT_TASK_CONTEXT_BYTES,
  );
  const context = compileTaskContext({ ...input(records, lead), maxOptionalContextBytes: 0 }),
    graph = compiledGraph(context.message);
  expect(context.manifest.maxBytes).toBe(DEFAULT_TASK_CONTEXT_BYTES);
  expect(context.manifest.usedBytes).toBeLessThan(DEFAULT_TASK_CONTEXT_BYTES * 0.65);
  expect(new Set(context.manifest.requiredTaskIds)).toEqual(
    new Set([...helpers.map(node => node.task.id), current.task.id, 'original_goal']),
  );
  expect(taskRecordIndex(context.message).map(row => row.id)).toEqual(research.map(node => node.task.id));
  expect(graph.filter(row => row.kind === 'lemma').map(row => row.type)).toEqual([
    ...helpers.map(node => node.task.type),
    current.task.type,
  ]);
  for (const helper of helpers) {
    const row = graph.find(row => row.id === helper.task.id);
    expect(row.evidence.verification.receipts).toEqual(helper.integratedCheck!.verification.results);
    expect(row.evidence).toMatchObject({
      commit: helper.integratedCheck!.commit,
      sourceDigest: helper.integratedCheck!.sourceDigest,
    });
  }
  expect(context.message).toContain('COMPLETE_OPEN_TASK_DESCRIPTION');
  expect(context.message).toContain('COMPLETE_OPEN_TASK_PREMISE');
});

it('keeps every off-closure task discoverable with zero optional context, including running, blocked and conditional work', () => {
  const condition = node(lemma('condition')),
    records = [
      {
        ...node({
          ...lemma('running', [], 'RUNNING_EXACT_TYPE'),
          ownerId: 'assigned-owner',
          status: 'paused' as const,
        }),
        status: 'running' as const,
        assignment: { ...assign(lemma('running')).assignment, workerId: 'live-worker' },
      },
      { ...node(lemma('blocked', ['condition'], 'BLOCKED_EXACT_TYPE')), status: 'blocked' as const },
      {
        ...node({ ...lemma('disconnected'), kind: 'research' as const, type: undefined }),
        status: 'completed' as const,
      },
      freshlyChecked(lemma('conditional', [], 'CONDITIONAL_EXACT_TYPE'), [
        { taskId: condition.task.id, taskDigest: taskVersion(condition.task) },
      ]),
      condition,
    ];
  const context = compileTaskContext({ ...input([...records, originalGoal()], lead), maxOptionalContextBytes: 0 }),
    index = taskRecordIndex(context.message);
  expect(context.manifest.requiredTaskIds).toEqual(['original_goal']);
  expect(index.map(row => row.id)).toEqual(records.map(record => record.task.id));
  for (const record of records)
    expect(index.find(row => row.id === record.task.id)).toMatchObject({
      taskDigest: taskVersion(record.task),
      recordDigest: mathDigest(canonicalMathJson(record)),
      kind: record.task.kind,
      status: record.task.status ?? 'active',
      executionStatus: record.status,
      dependsOn: record.task.dependsOn,
    });
  expect(index.find(row => row.id === 'running')).toMatchObject({
    owner: 'live-worker',
    status: 'paused',
    executionStatus: 'running',
  });
  expect(index.find(row => row.id === 'blocked').dependsOn).toEqual(['condition']);
  expect(context.message).not.toContain('RUNNING_EXACT_TYPE');
  expect(context.message).not.toContain('BLOCKED_EXACT_TYPE');
  expect(context.message).not.toContain('CONDITIONAL_EXACT_TYPE');
  expect(context.manifest.included).toContainEqual(
    expect.objectContaining({ id: 'task-record-index', required: true }),
  );
  expect(context.message).toContain(
    'Retrieve exact Lean types, premises, conditions, feedback and evidence before reasoning',
  );
  expect(context.message).toContain('Missing or mismatched records are unavailable');
});

it.each(['type', 'premises', 'control', 'feedback', 'proof'] as const)(
  'binds the complete indexed record when its %s changes',
  field => {
    const record = node({ ...lemma('indexed'), premises: ['initial premise'] }),
      compile = () =>
        taskRecordIndex(
          compileTaskContext({ ...input([record, originalGoal()], lead), maxOptionalContextBytes: 0 }).message,
        )[0],
      before = compile();
    if (field === 'type') record.task = { ...record.task, type: 'False' };
    if (field === 'premises') record.task = { ...record.task, premises: ['changed premise'] };
    if (field === 'control') record.task = { ...record.task, status: 'paused' };
    if (field === 'feedback') record.feedback = 'A precise new feedback diagnostic.';
    if (field === 'proof') record.proof = { ...checked(record.task), passed: false };
    const after = compile();
    expect(after.recordDigest).toBe(mathDigest(canonicalMathJson(record)));
    expect(after.recordDigest).not.toBe(before.recordDigest);
    if (['control', 'feedback', 'proof'].includes(field)) expect(after.taskDigest).toBe(before.taskDigest);
    else expect(after.taskDigest).not.toBe(before.taskDigest);
  },
);

it('keeps excluded checked-helper prompt size constant as receipt and reference inventories grow', () => {
  const helper = freshlyChecked(lemma('implementation')),
    wrapper = freshlyChecked(lemma('wrapper', ['implementation'])),
    goal = originalGoal(['wrapper']),
    compile = () => compileTaskContext({ ...input([helper, wrapper, goal], lead), maxOptionalContextBytes: 0 }),
    before = compile(),
    proof = helper.integratedCheck!;
  proof.verification.results = Array.from({ length: 2000 }, (_, index) => ({
    ...proof.verification.results[0],
    receiptId: `HISTORICAL_ONLY_RECEIPT_${index}`,
  }));
  proof.references!.inputs = Array.from({ length: 2000 }, (_, index) => ({
    file: 'Submission.lean',
    name: `HISTORICAL_ONLY_REFERENCE_${index}`,
    digest: mathDigest(`reference-${index}`),
  }));
  markTaskAcceptance(proof);
  const after = compile(),
    reference = helperCatalog(after.message)[0];
  expect(after.manifest.requiredTaskIds).toEqual(before.manifest.requiredTaskIds);
  expect(after.manifest.mandatoryBytes).toBe(before.manifest.mandatoryBytes);
  expect(after.manifest.usedBytes).toBe(before.manifest.usedBytes);
  expect(reference.recordDigest).toBe(mathDigest(canonicalMathJson(helper)));
  expect(reference.recordDigest).not.toBe(helperCatalog(before.message)[0].recordDigest);
  expect(after.message).not.toContain('HISTORICAL_ONLY_RECEIPT');
  expect(after.message).not.toContain('HISTORICAL_ONLY_REFERENCE');
  expect(compiledGraph(after.message).find(row => row.id === wrapper.task.id).evidence.verification.receipts).toEqual(
    wrapper.integratedCheck!.verification.results,
  );
});

it.each(['proposal', 'refutation'] as const)(
  'loads a current %s source and its delivery-input closure, not a stale one',
  kind => {
    const prerequisite = lemma('selected_input', [], 'EXACT_SELECTED_DELIVERY_INPUT'),
      source = { ...lemma('selected_source'), kind: 'research' as const, type: undefined },
      staleSource = { ...lemma('stale_source'), kind: 'research' as const, type: undefined },
      staleInput = lemma('stale_input', [], 'STALE_DELIVERY_INPUT'),
      finding = JSON.stringify({ conclusion: 'refuted', summary: 'A precise mathematical witness.' });
    const makeDelivery = (task: CooperativeTask, dependency: CooperativeTask): DeliveryRecord => ({
      ...delivery(task, task.id),
      kind: 'research',
      status: 'advisory',
      commit: proofCommit,
      findingDigest: mathDigest(finding),
      ...(kind === 'proposal' ? { lemmaRequests: [lemma(`${task.id}_proposal`, [dependency.id])] } : {}),
      dependencies: [{ taskId: dependency.id, taskDigest: taskVersion(dependency) }],
    });
    const records = [
      node(prerequisite),
      { ...node(source), finding },
      { ...node({ ...staleSource, revision: 1 }), finding },
      node(staleInput),
      originalGoal(),
    ];
    const cooperation = {
      tasks: records,
      deliveries: [makeDelivery(source, prerequisite), makeDelivery(staleSource, staleInput)],
    };
    const context = compileTaskContext({ ...input(records, lead), cooperation, maxOptionalContextBytes: 0 });
    expect(new Set(context.manifest.requiredTaskIds)).toEqual(new Set(['original_goal', source.id, prerequisite.id]));
    expect(context.message).toContain('EXACT_SELECTED_DELIVERY_INPUT');
    expect(context.message).not.toContain('STALE_DELIVERY_INPUT');
    expect(taskRecordIndex(context.message).map(row => row.id)).toEqual([staleSource.id, staleInput.id]);
  },
);

function unusedPlannedDependency() {
  const a = lemma('a'),
    b = lemma('b'),
    first = lemma('first', [a.id, b.id]),
    second = lemma('second', [first.id]);
  const oldProof = checked(a);
  oldProof.sourceDigest = 'STALE_UNUSED_A_SOURCE';
  oldProof.verification.results[0].receiptId = 'STALE_UNUSED_A_RECEIPT';
  const revisedA = { ...a, revision: 1, premises: ['Revised mathematical input'] };
  const waiting: TaskRecord = {
    ...node(revisedA),
    status: 'integrated',
    proof: oldProof,
    integratedCheck: oldProof,
    pendingValidation: {
      id: 'recheck-a',
      taskDigest: taskVersion(revisedA),
      canonicalCommit: proofCommit,
      environmentDigest: 'fixed-environment',
      problemReceiptDigest: problem.receiptDigest,
      proof: true,
    },
  };
  const proof = referenceProof(first);
  proof.references!.tasks = [{ taskId: b.id, taskDigest: taskVersion(b) }];
  markTaskReferences(proof);
  markTaskAcceptance(proof);
  const accepted: TaskRecord = { ...node(first), status: 'integrated', integratedCheck: proof };
  const action = assign(second);
  action.assignment.dependencies = [first, b].map(task => ({ taskId: task.id, taskDigest: taskVersion(task) }));
  const source = {
    ...input(
      [node(second), accepted, waiting, { ...node(b), status: 'integrated', integratedCheck: checked(b) }],
      action,
    ),
    environmentDigest: 'fixed-environment',
  };
  return { source, waiting, accepted, action };
}

it('uses host-checked actual dependencies without reviving an unused planned input awaiting revalidation', () => {
  const { source } = unusedPlannedDependency(),
    context = compileTaskContext(source);
  expect(context.manifest.requiredTaskIds).toEqual(['second', 'first', 'b']);
  expect(compiledGraph(context.message).find(row => row.id === 'first').evidence.references.tasks).toEqual([
    { taskId: 'b', taskDigest: taskVersion(lemma('b')) },
  ]);
  const unused = compiledGraph(context.message).find(row => row.id === 'a');
  expect(unused?.evidence).toBeUndefined();
  expect(context.message).not.toContain('STALE_UNUSED_A_SOURCE');
  expect(context.message).not.toContain('STALE_UNUSED_A_RECEIPT');
});

it.each([
  ['mandatory-recheck', 'evidence:a'],
  ['restored-references', 'evidence:a'],
  ['stale-actual-reference', 'dependency:b'],
  ['incomplete-receipts', 'evidence:first'],
] as const)('rejects %s instead of hiding required or unauthenticated stale evidence', (kind, reason) => {
  const { source, waiting, accepted, action } = unusedPlannedDependency();
  if (kind === 'mandatory-recheck')
    action.assignment.dependencies!.push({ taskId: waiting.task.id, taskDigest: taskVersion(waiting.task) });
  if (kind === 'restored-references') {
    accepted.integratedCheck = structuredClone(accepted.integratedCheck!);
    // Acceptance alone cannot restore the host's independent reference attribution.
    markTaskAcceptance(accepted.integratedCheck);
  }
  if (kind === 'stale-actual-reference') accepted.integratedCheck!.references!.tasks![0].taskDigest = 'old-b-version';
  if (kind === 'incomplete-receipts') accepted.integratedCheck!.verification.results = [];
  expect(() => compileTaskContext(source)).toThrow(`math_context_stale_required:${reason}`);
});
