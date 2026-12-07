import { describe, expect, it } from 'vitest';
import {
  COMPACT_CONTEXT_SOURCE_BYTES,
  compileContextSections,
  compileResearchContext,
  DEFAULT_OPTIONAL_TASK_CONTEXT_BYTES,
  DEFAULT_TASK_CONTEXT_BYTES,
  frozenSourceContext,
  type ResearchContextInput,
} from '../src/solver/contextCompiler';
import { buildResearchContext } from '../src/solver/modules/context';
import type { SolverProblem } from '../src/solver/problem';
import type { SolverRunState } from '../src/solver/archive';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';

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
const input = (): ResearchContextInput => ({
  problem,
  instructions: 'Strict Lean proof rules.',
  taskText: 'Prove the original target.',
  frozenContexts: { 'Submission.lean': frozenSourceContext(problem, 'Submission.lean', formal) },
});

it('retains current original-problem feedback without a cooperative assignment', () => {
  const context = compileResearchContext({ ...input(), feedback: 'S3_CURRENT_FAILURE', maxOptionalContextBytes: 0 });
  expect(context.message).toContain('S3_CURRENT_FAILURE');
  expect(context.manifest.included).toContainEqual(expect.objectContaining({ id: 'current-feedback', required: true }));
});

it('reports mandatory overflow instead of silently discarding the current failed goal', () => {
  expect(() =>
    compileResearchContext({
      ...input(),
      feedback: 'EXACT_FAILURE'.repeat(10000),
      maxContextBytes: 12000,
      maxOptionalContextBytes: 0,
    }),
  ).toThrow('math_context_mandatory_overflow:');
});

it('keeps exact mathematical contracts larger than the separate optional allowance', () => {
  const statement = '∀ n : Nat, ' + 'n = n ∧ '.repeat(10000) + 'True';
  const context = compileResearchContext({
    ...input(),
    problem: { ...problem, contract: { ...problem.contract, formalStatement: statement } },
    maxOptionalContextBytes: 0,
    optional: [{ id: 'unneeded-hint', kind: 'finding', text: 'OPTIONAL_UNNEEDED_HINT' }],
  });
  expect(context.message).toContain(statement);
  expect(context.manifest.mandatoryBytes).toBeGreaterThan(DEFAULT_OPTIONAL_TASK_CONTEXT_BYTES);
  expect(context.manifest.maxBytes).toBe(DEFAULT_TASK_CONTEXT_BYTES);
  expect(context.manifest.optionalBytes).toBe(0);
  expect(context.manifest.omitted).toContainEqual({ id: 'unneeded-hint', kind: 'finding', reason: 'optional-budget' });
});

it('does not fill the hard context budget with optional history and records why each hint was skipped', () => {
  const context = compileResearchContext({
    ...input(),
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
  expect(context.manifest.usedBytes).toBe(Buffer.byteLength(context.message) + Buffer.byteLength(input().instructions));
});

it.each([17, 32, 1000])(
  'keeps a full %i-item omission manifest with a bounded and verifiable inline preview',
  count => {
    const context = compileResearchContext({
      ...input(),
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
      Buffer.byteLength(context.message) + Buffer.byteLength(input().instructions),
    );
    expect(context.manifest.mandatoryBytes).toBeLessThan(8 * 1024);
  },
);

it.each([-1, NaN, Infinity, 1.5])('rejects invalid optional byte allowance %s', maxOptionalContextBytes => {
  expect(() => compileResearchContext({ ...input(), maxOptionalContextBytes })).toThrow(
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

it('requires immutable source retrieval and exact original target headers', () => {
  const context = compileResearchContext(input());
  expect(context.message).toContain('theorem target (h : n > 0) : n > 0');
  expect(() => compileResearchContext({ ...input(), problem: { ...problem, baseCommit: '' } })).toThrow(
    'math_context_missing_required:frozen-source-commit',
  );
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
    ...input(),
    soloWorkspace: true,
    problem: { ...problem, trustedFiles: { 'Challenge.lean': mathDigest(formal) } },
    feedback: 'CURRENT_CHECK_FEEDBACK',
  };
  const sourceMarker = 'Proof body omitted by the host context compiler';

  it('sends one complete statement and records the manifest separately from the prompt', () => {
    const { message, manifest } = compileResearchContext(solo);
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
    const multi = compileResearchContext({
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
    const cited = compileResearchContext({
      ...solo,
      problem: largeProblem,
      frozenContexts: undefined,
    });
    expect(cited.message).toContain('generated/p/Challenge.lean');
    expect(cited.message).toContain(baseCommit);
    expect(cited.message).toContain('git show COMMIT:PATH');
    expect(cited.message).not.toContain(large);
  });

  it('still projects frozen sources for a non-skill single solver', () => {
    const { message } = compileResearchContext({ ...solo, soloWorkspace: false });
    expect(message).toContain('Context compilation manifest:');
    expect(message).toContain(sourceMarker);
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
      return compileResearchContext({
        ...input(),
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

it('fails closed for unavailable frozen context instead of substituting a context digest', () => {
  expect(() => compileResearchContext({ ...input(), frozenContexts: undefined })).toThrow(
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
