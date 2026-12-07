import { afterEach, describe, expect, it, vi } from 'vitest';
import type { SolverRunState } from '../src/solver/archive';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { DEFAULT_TASK_CONTEXT_BYTES, frozenSourceContext } from '../src/solver/contextCompiler';
import { buildResearchContext, finalizeResearchDispatch } from '../src/solver/modules/context';
import type { LeanResidualGoal } from '../src/math/leanResidualGoals';
import type { SolverProblem } from '../src/solver/problem';

const diagnostics = vi.hoisted(() => ({ goals: [] as LeanResidualGoal[] }));
vi.mock('../src/math/leanResidualGoals', async original => ({
  ...(await original<typeof import('../src/math/leanResidualGoals')>()),
  readLeanResidualGoalSnapshot: () => ({ goals: diagnostics.goals, omissions: [] }),
}));
afterEach(() => {
  diagnostics.goals = [];
});

const baseCommit = 'a'.repeat(40);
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
const frozenContexts = { 'Submission.lean': frozenSourceContext(problem, 'Submission.lean', formal) };
const sourceFeedback = 'Repair the current diagnostic: EXACT_CURRENT_GOAL';
function researchContext(maxOptionalContextBytes = 0) {
  return buildResearchContext(problem, { environmentDigest: 'environment' } as SolverRunState, {
    root: '/runtime',
    worktree: '/unavailable/context-budget-fixture',
    taskText: 'Prove the original target.',
    retrievalRoot: '/unavailable/context-budget-fixture',
    environment: {},
    frozenContexts,
    sourceFeedback,
    maxOptionalContextBytes,
  });
}

describe('bounded continuation dispatch', () => {
  it.each([false, true])(
    'accounts for the exact final dispatch and checkpoint instruction (continuation=%s)',
    continuation => {
      const context = researchContext();
      const final = finalizeResearchDispatch(context, {
        continuation,
        checkpointInstruction: 'SAVE_REQUESTED_CHECKPOINT',
      });
      const marker = '\n\nContext compilation manifest:\n',
        boundary = final.message.lastIndexOf(marker);
      const content = final.message.slice(0, boundary);
      expect(final.message).toContain('SAVE_REQUESTED_CHECKPOINT');
      expect(final.message).toContain(sourceFeedback);
      expect(final.manifest!.usedBytes).toBe(Buffer.byteLength(final.instructions) + Buffer.byteLength(final.message));
      expect(final.manifest!.usedBytes).toBeLessThanOrEqual(DEFAULT_TASK_CONTEXT_BYTES);
      expect(final.manifest!.contentDigest).toBe(
        mathDigest(JSON.stringify({ instructions: final.instructions, message: content })),
      );
      expect(JSON.parse(final.message.slice(boundary + marker.length))).toEqual(final.manifest);
      expect(final.manifest!.included).toContainEqual(
        expect.objectContaining({ id: 'dispatch-checkpoint-instruction', required: true }),
      );
    },
  );

  it('uses the optional budget for residual feedback in a same-thread dispatch', () => {
    diagnostics.goals = residualDiagnostics();
    const context = researchContext();
    const final = finalizeResearchDispatch(context, { continuation: true });
    expect(final.message).not.toContain('RESIDUAL_SENTINEL');
    expect(final.manifest!.optionalBytes).toBe(0);
    expect(final.manifest!.omitted.filter(item => item.id.startsWith('residual-goal:'))).toHaveLength(8);
  });

  it('reselects optional feedback to make room for a required prefix', () => {
    diagnostics.goals = residualDiagnostics();
    const context = researchContext(64 * 1024);
    const before = context.manifest!;
    expect(before.optionalBytes).toBeGreaterThan(0);
    const prefix = 'CHECKPOINT_REQUEST\n' + 'x'.repeat(DEFAULT_TASK_CONTEXT_BYTES - before.mandatoryBytes - 10000);
    const final = finalizeResearchDispatch(context, { checkpointInstruction: prefix });
    expect(final.manifest!.optionalBytes).toBeLessThan(before.optionalBytes);
    expect(final.manifest!.usedBytes).toBe(Buffer.byteLength(final.instructions) + Buffer.byteLength(final.message));
    expect(final.manifest!.usedBytes).toBeLessThanOrEqual(DEFAULT_TASK_CONTEXT_BYTES);
    expect(final.message).toContain(prefix);
  });

  it('refuses an oversized required prefix rather than dropping the checkpoint request', () => {
    const context = researchContext();
    expect(() =>
      finalizeResearchDispatch(context, {
        continuation: true,
        checkpointInstruction: 'x'.repeat(DEFAULT_TASK_CONTEXT_BYTES),
      }),
    ).toThrow('math_context_mandatory_overflow:');
  });

  it('applies the hard budget to a custom M4 continuation without a recompilation callback', () => {
    const context = researchContext();
    expect(() =>
      finalizeResearchDispatch(
        { ...context, compileDispatch: undefined, continuationMessage: 'x'.repeat(DEFAULT_TASK_CONTEXT_BYTES) },
        { continuation: true },
      ),
    ).toThrow('math_context_mandatory_overflow:');
  });

  it.each([false, true])(
    'honors custom M4 replacements that inherit the built-in compiler (continuation=%s)',
    continuation => {
      const context = researchContext();
      const message = '{"custom":"no inherited peer history"}',
        instructions = 'Custom M4 instructions';
      const final = finalizeResearchDispatch({ ...context, message, instructions }, { continuation });
      expect(final.message).toBe(message);
      expect(final.instructions).toBe(instructions);
      expect(final.manifest!.usedBytes).toBe(Buffer.byteLength(instructions) + Buffer.byteLength(message));
      expect(final.manifest!.contentDigest).toBe(mathDigest(JSON.stringify({ instructions, message })));
      expect(final.manifest!.included.map(item => item.id)).toEqual(['dispatch-message']);
    },
  );

  it('still checks the budget when a custom M4 inherits the built-in compiler', () => {
    const context = researchContext();
    expect(() => finalizeResearchDispatch({ ...context, message: 'x'.repeat(DEFAULT_TASK_CONTEXT_BYTES) })).toThrow(
      'math_context_mandatory_overflow:',
    );
  });

  it.each([false, true])(
    'preserves a custom M4 wire format and its source inventory (continuation=%s)',
    continuation => {
      const context = researchContext();
      const message = JSON.stringify({ finding: 'A supplied exact dependency finding.' });
      const included = [
        { id: 'knowledge:prior', kind: 'finding' as const, required: false, bytes: Buffer.byteLength(message) },
      ];
      const omitted = [{ id: 'finding:other', kind: 'finding' as const, reason: 'optional-budget' as const }];
      const manifest = { ...context.manifest!, included, omitted, optionalBytes: Buffer.byteLength(message) };
      const final = finalizeResearchDispatch(
        {
          ...context,
          compileDispatch: undefined,
          message,
          continuationMessage: message,
          manifest,
          continuationManifest: undefined,
          knowledgeRetrievals: [
            {
              sectionId: 'knowledge:prior',
              catalogDigest: 'catalog',
              searchInputDigest: 'search',
              consumer: { taskId: 'current' },
              candidateIds: ['prior'],
              routeFindingIds: [],
              included: true,
            },
          ],
        },
        { continuation },
      );
      expect(final.message).toBe(message);
      expect(JSON.parse(final.message)).toEqual({ finding: 'A supplied exact dependency finding.' });
      expect(final.manifest!.included).toEqual(included);
      expect(final.manifest!.omitted).toEqual(omitted);
      expect(final.knowledgeRetrievals![0].included).toBe(true);
      expect(final.manifest!.usedBytes).toBe(Buffer.byteLength(final.instructions) + Buffer.byteLength(message));
      expect(final.manifest!.contentDigest).toBe(
        mathDigest(JSON.stringify({ instructions: final.instructions, message })),
      );
    },
  );

  it('accepts a custom prompt exactly at its hard byte boundary without adding inline metadata', () => {
    const instructions = 'Custom prompt instructions.';
    const message = 'x'.repeat(DEFAULT_TASK_CONTEXT_BYTES - Buffer.byteLength(instructions));
    const final = finalizeResearchDispatch({
      instructions,
      message,
      scope: 'original-problem-and-allowed-library',
      sources: { problemReceiptDigest: problem.receiptDigest },
    });
    expect(final.message).toBe(message);
    expect(final.manifest!.usedBytes).toBe(DEFAULT_TASK_CONTEXT_BYTES);
  });
});

function residualDiagnostics(): LeanResidualGoal[] {
  return Array.from({ length: 8 }, (_, index) => ({
    authority: 'advisory-lean-process',
    consumer: { theoremName: 'Original.target', proofPath: 'Submission.lean' },
    goalText: `RESIDUAL_SENTINEL_${index} ` + 'h'.repeat(15_000),
    sourceDigest: 'source',
    environmentDigest: 'environment',
    toolIdentity: 'tool',
    artifact: { path: `artifact${index}`, digest: `digest${index}` },
    file: 'Submission.lean',
    line: index + 1,
    column: 0,
  }));
}
