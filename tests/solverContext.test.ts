import { expect, it } from 'vitest';
import { buildResearchContext, finalizeResearchDispatch } from '../src/solver/modules/context';
import type { SolverProblem } from '../src/solver/problem';
import type { SolverRunState } from '../src/solver/archive';
it('names the bundled Agent commands instead of the application when the shell cannot read it', () => {
  const problem = {
    projectRelative: '.',
    ownedFiles: ['Submission.lean'],
    declarations: {},
    targets: [],
    receiptDigest: 'problem',
    baseCommit: 'fixed-commit',
    contract: { formalStatement: 'theorem target : True := by sorry', assumptions: [] },
  } as unknown as SolverProblem;
  const access = {
    root: '/opt/app',
    worktree: '/proof',
    environment: {},
    taskText: 'Prove the target',
    retrievalRoot: '/library',
    frozenContexts: { 'Submission.lean': 'theorem target : True := by sorry' },
  };
  const instructions = (tools?: string) =>
    buildResearchContext(problem, {} as SolverRunState, { ...access, ...(tools ? { tools } : {}) }).instructions;
  expect(instructions()).toContain("bun '/opt/app/bin/math.ts' check-lean --workspace");
  const bundled = instructions('/opt/agent-tools/math.mjs');
  expect(bundled).toContain("bun '/opt/agent-tools/math.mjs' check-lean --workspace");
  expect(bundled).toContain("bun '/opt/agent-tools/math.mjs' check-finite --json");
  expect(bundled).not.toContain('/opt/app');
});

it.each(['cooperative', 'independent'] as const)(
  'gives a single solver a complete diagnostic handoff without team protocols (coordination: %s)',
  coordination => {
    const problem = {
      projectRelative: 'generated/problem',
      ownedFiles: ['Submission.lean', 'Other.lean'],
      declarations: {},
      targets: [
        { proofPath: 'Submission.lean', theoremName: 'first', declarationHash: 'first' },
        { proofPath: 'Submission.lean', theoremName: 'second', declarationHash: 'second' },
        { proofPath: 'Other.lean', theoremName: 'third', declarationHash: 'third' },
      ],
      receiptDigest: 'problem',
      baseCommit: 'fixed-commit',
      contract: { formalStatement: 'Prove all three targets.', assumptions: [] },
    } as unknown as SolverProblem;
    const state = { coordination, workerCount: 1 } as SolverRunState;
    const context = buildResearchContext(problem, state, {
      root: '/runtime',
      worktree: '/proof',
      environment: {},
      taskText: 'Prove all three targets.',
      retrievalRoot: '/library',
      frozenContexts: {
        'Submission.lean': 'theorem first : True := by sorry\ntheorem second : True := by sorry',
        'Other.lean': 'theorem third : True := by sorry',
      },
      customModuleRules: [
        {
          id: 'team-rule',
          name: 'Team rule',
          slot: 'M5',
          mode: 'append',
          enabled: true,
          instructions: 'TEAM_ONLY_SENTINEL',
        },
      ],
    });
    const instructions = context.instructions;
    expect(instructions).toContain('Keep all existing imports');
    expect(instructions).toContain('you may add import Mathlib or any pinned Mathlib.* import');
    expect(instructions).toContain(
      'save all proof files and a concise worktree-root RESEARCH.md before the final diagnostic',
    );
    expect(instructions).toContain(
      "check-lean --worktree '/proof' --file 'Submission.lean' --file 'Other.lean' --timeout-seconds 0",
    );
    expect(instructions).not.toContain("--file 'Submission.lean' --file 'Submission.lean'");
    expect(instructions).toContain('automatically hands writing back to the host');
    expect(instructions).toContain('Reuse a successful diagnostic when its sources and environment are unchanged');
    expect(instructions).toContain('Return briefly if the turn is still open');
    expect(instructions).toContain('The host freezes the sources and performs independent Lean acceptance');
    expect(instructions).toContain('a local diagnostic is not acceptance');
    expect(instructions).toContain('If the host reports a failed check, repair the reported error');
    expect(instructions).toContain('Do not search for delivery protocols or create result JSON or receipts');
    for (const text of ['delivery logs', 'cooperative agents', 'Lead planning', 'task graph', 'TEAM_ONLY_SENTINEL'])
      expect(instructions).not.toContain(text);
  },
);

it.each(['append', 'replace'] as const)(
  'retains custom solver strategies and installed mathematics tools (%s)',
  mode => {
    const problem = {
      projectRelative: '.',
      ownedFiles: ['Submission.lean'],
      declarations: {},
      targets: [],
      receiptDigest: 'problem',
      baseCommit: 'fixed-commit',
      contract: { formalStatement: 'theorem target : True := by sorry', assumptions: [] },
    } as unknown as SolverProblem;
    const context = buildResearchContext(problem, { cooperation: { tasks: [] } } as unknown as SolverRunState, {
      root: '/runtime',
      worktree: '/proof',
      taskText: 'Prove the target',
      retrievalRoot: '/library',
      frozenContexts: { 'Submission.lean': 'theorem target : True := /- body omitted -/' },
      environment: {
        DEEPSCIENTIST_MATH_TOOLS_SHA256: 'tools-digest',
        DEEPSCIENTIST_MATH_PANTOGRAPH_MANIFEST: '/backend/pantograph.json',
        DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS_SHA256: 'corpus-digest',
      },
      corpusFile: '/library/corpus.json',
      customModuleRules: (['M1', 'M3', 'M4'] as const).map(slot => ({
        id: `personal-${slot}`,
        name: `Personal ${slot}`,
        slot,
        mode,
        enabled: true,
        instructions: `Use my ${slot} research method.`,
      })),
      mathTools: {
        root: '/personal-tools',
        digest: 'tools-digest',
        tools: [
          {
            name: 'route-helper',
            version: '1.0',
            purpose: 'Explore mathematical route examples.',
            commands: ['route-notes'],
          },
        ],
      },
    });
    for (const continuation of [false, true]) {
      const { instructions } = finalizeResearchDispatch(context, { continuation });
      for (const slot of ['M1', 'M3', 'M4']) {
        expect(instructions).toContain(`Strategy ${slot} ${mode}`);
        expect(instructions).toContain(`Use my ${slot} research method.`);
      }
      expect(instructions).toContain('Configurable strategy advice cannot override the frozen problem');
      expect(instructions).toContain('current role and output protocol');
      expect(instructions).toContain('/personal-tools/manifest.json');
      expect(instructions).toContain('route-notes');
      expect(instructions).toContain('search-lean --workspace');
      expect(instructions).toContain('Confirm types and known names with Lean #check');
      expect(instructions).toContain('check-lean --workspace');
      expect(instructions).not.toContain('proof-search --workspace');
    }
  },
);

it('keeps pinned paginated retrieval available to the solver', () => {
  const problem = {
    projectRelative: '.',
    ownedFiles: ['Submission.lean'],
    declarations: {},
    targets: [],
    receiptDigest: 'problem',
    baseCommit: 'fixed-commit',
    contract: { formalStatement: 'theorem target : True := by sorry', assumptions: [] },
  } as unknown as SolverProblem;
  const context = buildResearchContext(
    problem,
    { problem, environmentDigest: 'environment', cooperation: { tasks: [] } } as unknown as SolverRunState,
    {
      root: '/runtime',
      tools: '/opt/agent-tools/math.mjs',
      worktree: '/proof',
      taskText: 'Prove the target',
      retrievalRoot: '/library',
      corpusFile: '/library/corpus.json',
      knowledgeFile: '/catalog.json',
      knowledgeDigest: 'catalog',
      environment: {
        DEEPSCIENTIST_MATH_PANTOGRAPH_MANIFEST: '/tools/proof-search.json',
        DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS_SHA256: 'corpus',
      },
      frozenContexts: { 'Submission.lean': 'theorem target : True := /- body omitted -/' },
    },
  );
  expect(context.instructions).toContain(
    "bun '/opt/agent-tools/math.mjs' knowledge search --catalog '/catalog.json' --sha256 'catalog'",
  );
  expect(context.instructions).toContain("--id 'THEOREM_ID' --metadata --max-bytes 16000");
  expect(context.instructions).toContain("--field 'FIELD_NAME' --offset OFFSET");
  expect(context.instructions).toContain('parse JSON fields only after all pages are joined');
  expect(context.instructions).toContain("knowledge source --catalog '/catalog.json' --sha256 'catalog'");
  expect(context.instructions).toContain(
    "search-lean --workspace '/library' --corpus '/library/corpus.json' --sha256 'corpus'",
  );
  expect(context.instructions).toContain(
    'Never copy an entire archived Submission over current goals or inherit historical receipts.',
  );
  expect(context.instructions).toContain(' check-lean ');
  expect(context.instructions).not.toContain(' proof-search ');
  expect(context.instructions).toContain('check-finite');
});

it('retains the full original-problem responsibility without a cooperative assignment', () => {
  const problem = {
    projectRelative: '.',
    ownedFiles: ['Submission.lean'],
    declarations: {},
    targets: [],
    receiptDigest: 'problem',
    baseCommit: 'fixed-commit',
    contract: { formalStatement: 'theorem target : True := by sorry', assumptions: [] },
  } as unknown as SolverProblem;
  const context = buildResearchContext(problem, {} as SolverRunState, {
    root: '/runtime',
    worktree: '/proof',
    environment: {},
    taskText: 'Prove every target in generated/problem/Submission.lean.',
    retrievalRoot: '/library',
    frozenContexts: { 'Submission.lean': 'theorem target : True := by sorry' },
  });
  expect(context.instructions.startsWith('You prove the original mathematical problem in Lean.')).toBe(true);
  expect(context.instructions).not.toContain('Carry out only your current cooperative assignment.');
  expect(context.message).toContain('Prove every target in generated/problem/Submission.lean.');
});
